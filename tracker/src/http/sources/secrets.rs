//! Pasted secrets and the worker keys they are sealed to (docs/design/sources.md,
//! "Where secrets live"). An org admin registers each worker's public key for
//! its group; the dashboard seals a pasted token or App key to every active
//! key of the connection's group, so the tracker, its logs and its cache see
//! only ciphertext. The ciphertext waits in the team's cache under
//! `ingest/secret/{connection}`; the org log carries only `sealed:<name>` and
//! the version.

use std::collections::BTreeSet;
use std::sync::Arc;

use axum::Json;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kbl_core::names::Key;
use kbl_core::org::{ConnectionApp, ORG_FORMAT_V5, OrgRecord, TeamName};
use kbl_core::org_fold::OrgState;
use kbl_core::sealed::{Envelope, MAX_ENVELOPE_BYTES, PublicKey};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{MAX_SMALL_BODY, Power, body, decode, view, who, write};
use crate::felix::Broker;
use crate::http::{App, refused};
use crate::tracker::Tracker;

/// Versions of a connection's secret kept: the newest and the one before,
/// so a worker that has not read the new version yet still opens its own.
pub(crate) const KEPT_VERSIONS: usize = 2;

/// Tries at the cache entry before a write gives up.
const TRIES: usize = 6;

/// A connection's sealed secrets as the cache holds them.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Sealed {
    #[serde(default)]
    versions: Vec<Envelope>,
}

impl Sealed {
    fn at(&self, version: u64) -> Option<&Envelope> {
        self.versions.iter().find(|e| e.version == version)
    }
}

fn down() -> Response {
    refused(
        StatusCode::BAD_GATEWAY,
        "could not reach the cache",
        "felix_unavailable",
    )
}

fn team_unavailable() -> Response {
    refused(
        StatusCode::SERVICE_UNAVAILABLE,
        "the team is not serving; it is being started again",
        "team_unavailable",
    )
}

/// The reference a connection holds once its secret was pasted.
pub(crate) fn sealed_ref(connection: &Key) -> String {
    format!("sealed:{connection}")
}

/// The active keys of `group` in `team`, by id.
fn active_keys(s: &OrgState, team: &TeamName, group: &Key) -> BTreeSet<String> {
    s.group_keys(team, group)
        .map(|(k, _)| k.as_str().to_owned())
        .collect()
}

/// The keys of `group` as the dashboard shows them: id, public key and the
/// fingerprint the worker printed.
pub(crate) fn key_rows(s: &OrgState, team: &TeamName, group: &Key) -> Vec<Value> {
    s.group_keys(team, group)
        .filter_map(|(id, public)| {
            let k = PublicKey::from_base64(public).ok()?;
            Some(json!({ "id": id, "public": public, "fingerprint": k.fingerprint() }))
        })
        .collect()
}

/// The recipients the connection's current secret is sealed to, when it is
/// sealed and the cache holds it.
pub(crate) async fn sealed_to<B: Broker>(
    tracker: &Tracker<B>,
    connection: &Key,
    version: u64,
) -> Option<Vec<String>> {
    let (all, _) = tracker
        .sealed_secret::<Sealed>(connection)
        .await
        .ok()
        .flatten()?;
    let e = all.at(version)?;
    Some(e.recipient_keys().into_iter().map(str::to_owned).collect())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretBody {
    envelope: Envelope,
    /// The GitHub App the pasted private key belongs to. None for a token.
    #[serde(default)]
    app: Option<ConnectionApp>,
}

/// `PUT /v1/teams/{team}/connections/{name}/secret` `{envelope, app?}`. Org
/// admin. Takes a secret sealed in the browser to exactly the group's active
/// keys, at the connection's next secret version, keeps it in the cache and
/// points the connection at it: `connection_set` to `sealed:<name>` (with the
/// App, if any), or `connection_rotated` when it already was.
pub(super) async fn put_secret<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    name: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::OrgAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(name) = Key::new(decode(name)) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "a connection name is a key",
            "invalid",
        );
    };
    let b: SecretBody = match body(req, MAX_ENVELOPE_BYTES + MAX_SMALL_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    if let Err(e) = b.envelope.check() {
        return refused(StatusCode::BAD_REQUEST, &e.to_string(), "bad_envelope");
    }
    if b.envelope.team != who.team.as_str() || b.envelope.connection != name.as_str() {
        return refused(
            StatusCode::BAD_REQUEST,
            "the secret was sealed for another team or connection",
            "bad_envelope",
        );
    }
    let plan = view(&who, |s| {
        let c = s.connection(&who.team, &name)?;
        Some((c.clone(), active_keys(s, &who.team, &c.group), s.format()))
    });
    let (c, keys, format) = match plan {
        Ok(Some(p)) => p,
        Ok(None) => {
            return refused(
                StatusCode::NOT_FOUND,
                "no such connection",
                "unknown_connection",
            );
        }
        Err(res) => return *res,
    };
    if format < ORG_FORMAT_V5 {
        return refused(
            StatusCode::CONFLICT,
            "raise the org format to 5 before pasting a secret",
            "format",
        );
    }
    if b.app.is_some() && c.vendor != "github" {
        return refused(
            StatusCode::BAD_REQUEST,
            "only a GitHub connection has an App",
            "invalid",
        );
    }
    if keys.is_empty() {
        return refused(
            StatusCode::CONFLICT,
            "the connection's worker group has no registered key; add the key its worker prints",
            "no_worker_keys",
        );
    }
    let to: BTreeSet<String> = b
        .envelope
        .recipient_keys()
        .into_iter()
        .map(str::to_owned)
        .collect();
    if to != keys {
        return refused(
            StatusCode::CONFLICT,
            "the secret is not sealed to exactly the group's active keys; reload and paste again",
            "recipients_changed",
        );
    }
    let next = c.secret_version + 1;
    if b.envelope.version != next {
        return refused(
            StatusCode::CONFLICT,
            "the connection's secret changed meanwhile; reload and paste again",
            "stale_version",
        );
    }
    let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
        return team_unavailable();
    };
    let mut stored = false;
    for _ in 0..TRIES {
        let (mut all, version) = match tracker.sealed_secret::<Sealed>(&name).await {
            Ok(Some((s, v))) => (s, Some(v)),
            Ok(None) => (Sealed::default(), None),
            Err(_) => return down(),
        };
        // A version past the log's is left from a paste whose record did not
        // land; this one takes its place.
        all.versions.retain(|e| e.version < next);
        all.versions.push(b.envelope.clone());
        let drop = all.versions.len().saturating_sub(KEPT_VERSIONS);
        all.versions.drain(..drop);
        match tracker.put_sealed_secret(&name, &all, version).await {
            Ok(true) => {
                stored = true;
                break;
            }
            Ok(false) => {}
            Err(_) => return down(),
        }
    }
    if !stored {
        return down();
    }
    let reference = sealed_ref(&name);
    if c.secret.as_deref() == Some(reference.as_str()) && c.app == b.app {
        let record = OrgRecord::ConnectionRotated {
            team: who.team.clone(),
            name,
            version: next,
        };
        return write(&who, record).await;
    }
    let set = OrgRecord::ConnectionSet {
        team: who.team.clone(),
        name: name.clone(),
        vendor: c.vendor.clone(),
        group: c.group.clone(),
        pool: c.pool.clone(),
        sources: c.sources.clone(),
        secret: Some(reference.clone()),
        app: b.app,
    };
    if c.secret.as_deref() != Some(reference.as_str()) {
        // A new reference moves the version on by itself.
        return write(&who, set).await;
    }
    // Already sealed with another App: the App changes, then the version.
    if let Err(e) = who.org.append(who.by.clone(), set).await {
        return super::org_error(e);
    }
    let record = OrgRecord::ConnectionRotated {
        team: who.team.clone(),
        name,
        version: next,
    };
    write(&who, record).await
}

/// `GET /v1/teams/{team}/worker-keys/{group}`: the group's active keys with
/// their fingerprints, for the paste dialog to show before it seals.
pub(super) async fn list_keys<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    group: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::Viewer) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(group) = Key::new(decode(group)) else {
        return refused(StatusCode::BAD_REQUEST, "a group is a key", "invalid");
    };
    match view(&who, |s| key_rows(s, &who.team, &group)) {
        Ok(keys) => Json(json!({ "group": group, "keys": keys })).into_response(),
        Err(res) => *res,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct KeyBody {
    /// The line `kbl-ingest key` prints, or the bare public key.
    key: String,
}

/// `POST /v1/teams/{team}/worker-keys/{group}` `{key}`: `ingest_key_added`.
/// Org admin, after comparing the fingerprint with the worker's output.
pub(super) async fn add_key<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    group: &str,
    req: Request,
) -> Response {
    let who = match who(app, team, req.headers(), Power::OrgAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Ok(group) = Key::new(decode(group)) else {
        return refused(StatusCode::BAD_REQUEST, "a group is a key", "invalid");
    };
    let b: KeyBody = match body(req, MAX_SMALL_BODY).await {
        Ok(b) => b,
        Err(res) => return *res,
    };
    let Ok(public) = PublicKey::parse(&b.key) else {
        return refused(
            StatusCode::BAD_REQUEST,
            "that is not a worker key; paste the line `kbl-ingest key` prints",
            "bad_key",
        );
    };
    let Ok(id) = Key::new(public.id()) else {
        return refused(StatusCode::BAD_REQUEST, "bad key id", "bad_key");
    };
    let record = OrgRecord::IngestKeyAdded {
        team: who.team.clone(),
        group,
        key: id,
        public: public.to_base64(),
    };
    write(&who, record).await
}

/// `DELETE /v1/teams/{team}/worker-keys/{group}/{id}?force=true`:
/// `ingest_key_retired`. Org admin. Refused while a pasted secret of the
/// group is sealed to no other active key, so no worker would be left able
/// to open it, unless `force` (a lost or leaked key).
pub(super) async fn retire_key<B: Broker>(
    app: &Arc<App<B>>,
    team: &str,
    tail: &str,
    req: Request,
) -> Response {
    let force = req
        .uri()
        .query()
        .unwrap_or("")
        .split('&')
        .any(|p| p == "force=true" || p == "force=1");
    let who = match who(app, team, req.headers(), Power::OrgAdmin) {
        Ok(w) => w,
        Err(res) => return *res,
    };
    let Some((group, id)) = tail.split_once('/') else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let (Ok(group), Ok(id)) = (Key::new(decode(group)), Key::new(decode(id))) else {
        return refused(StatusCode::BAD_REQUEST, "group and key are keys", "invalid");
    };
    let sealed = view(&who, |s| {
        let others: BTreeSet<String> = active_keys(s, &who.team, &group)
            .into_iter()
            .filter(|k| k != id.as_str())
            .collect();
        let mine: Vec<(Key, u64)> = s
            .connections_in(&who.team)
            .filter(|(n, c)| c.group == group && c.secret.as_deref() == Some(&sealed_ref(n)))
            .map(|(n, c)| (n.clone(), c.secret_version))
            .collect();
        (others, mine)
    });
    let (others, mine) = match sealed {
        Ok(x) => x,
        Err(res) => return *res,
    };
    if !force && !mine.is_empty() {
        let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
            return team_unavailable();
        };
        let mut stranded = Vec::new();
        for (name, version) in mine {
            let to = sealed_to(&tracker, &name, version)
                .await
                .unwrap_or_default();
            if !to.iter().any(|k| others.contains(k)) {
                stranded.push(name);
            }
        }
        if !stranded.is_empty() {
            let names: Vec<&str> = stranded.iter().map(Key::as_str).collect();
            return refused(
                StatusCode::CONFLICT,
                &format!(
                    "no other active key can open the secret of {}; paste it again after adding a key, or retire with force",
                    names.join(", ")
                ),
                "last_key",
            );
        }
    }
    let record = OrgRecord::IngestKeyRetired {
        team: who.team.clone(),
        group,
        key: id,
    };
    write(&who, record).await
}

/// The sealed secret an ingest worker asks for: its connection's, at the
/// given version or the current one. Ciphertext only; the worker opens it.
pub(crate) async fn for_worker<B: Broker>(
    tracker: &Tracker<B>,
    connection: &Key,
    version: u64,
) -> Result<Option<Envelope>, ()> {
    match tracker.sealed_secret::<Sealed>(connection).await {
        Ok(Some((all, _))) => Ok(all.at(version).cloned()),
        Ok(None) => Ok(None),
        Err(_) => Err(()),
    }
}
