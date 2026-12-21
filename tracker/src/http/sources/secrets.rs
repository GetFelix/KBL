//! Pasted secrets and the worker keys they are sealed to (docs/design/sources.md,
//! "Where secrets live"). An org admin registers each worker's public key for
//! its group; the dashboard seals a pasted token or App key to every active
//! key of the connection's group, so the tracker, its logs and its cache see
//! only ciphertext. The ciphertext waits in the team's cache under
//! `ingest/secret/{connection}`; the org log carries only `sealed:<name>` and
//! the version.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::Json;
use axum::extract::Request;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use kbl_core::names::Key;
use kbl_core::org::{ConnectionApp, ORG_FORMAT_V5, OrgRecord, TeamName};
use kbl_core::org_fold::OrgState;
use kbl_core::sealed::{Envelope, MAX_ENVELOPE_BYTES, PublicKey, SecretKey, reseal_proof};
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

/// A connection's sealed secrets as the cache holds them, with what the
/// tracker knows about each version and never puts on the log.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Sealed {
    #[serde(default)]
    versions: Vec<Envelope>,
    /// The private half of the key a worker proves itself against when it
    /// re-seals. It opens no secret.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    challenge: Option<String>,
    /// Per version, the keys it was sealed to before a re-seal: each of
    /// their holders could read it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    ever: BTreeMap<u64, BTreeSet<String>>,
    /// Per version, the keys retired by force that could read it: the secret
    /// is to be rotated at the vendor.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    exposed: BTreeMap<u64, BTreeSet<String>>,
    /// Per version, the day the vendor's credential stops working, as the
    /// person who pasted it gave it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    expires: BTreeMap<u64, String>,
}

impl Sealed {
    fn at(&self, version: u64) -> Option<&Envelope> {
        self.versions.iter().find(|e| e.version == version)
    }

    fn recipients(&self, version: u64) -> BTreeSet<String> {
        self.at(version).map(recipients).unwrap_or_default()
    }

    /// Every key `version` was ever sealed to.
    fn opened_by(&self, version: u64) -> BTreeSet<String> {
        let mut all = self.recipients(version);
        all.extend(self.ever.get(&version).into_iter().flatten().cloned());
        all
    }

    fn challenge_key(&self) -> Option<SecretKey> {
        SecretKey::from_base64(self.challenge.as_deref()?).ok()
    }

    /// Draws the challenge key when there is none yet.
    fn draw_challenge(&mut self) -> bool {
        if self.challenge_key().is_some() {
            return false;
        }
        let mut b = [0u8; 32];
        if getrandom::fill(&mut b).is_err() {
            return false;
        }
        self.challenge = Some(SecretKey::from_bytes(b).to_base64());
        true
    }

    /// Forgets what was known of versions no longer kept.
    fn prune(&mut self) {
        let kept: BTreeSet<u64> = self.versions.iter().map(|e| e.version).collect();
        self.ever.retain(|v, _| kept.contains(v));
        self.exposed.retain(|v, _| kept.contains(v));
        self.expires.retain(|v, _| kept.contains(v));
    }
}

fn recipients(e: &Envelope) -> BTreeSet<String> {
    e.recipient_keys().into_iter().map(str::to_owned).collect()
}

/// Changes a connection's cache entry with a version-checked write, trying
/// again when another write got there first. `change` answers whether there
/// is anything to write.
async fn update<B: Broker>(
    tracker: &Tracker<B>,
    connection: &Key,
    mut change: impl FnMut(&mut Sealed) -> Result<bool, Box<Response>>,
) -> Result<(), Box<Response>> {
    for _ in 0..TRIES {
        let (mut all, version) = match tracker.sealed_secret::<Sealed>(connection).await {
            Ok(Some((s, v))) => (s, Some(v)),
            Ok(None) => (Sealed::default(), None),
            Err(_) => return Err(Box::new(down())),
        };
        if !change(&mut all)? {
            return Ok(());
        }
        all.prune();
        match tracker.put_sealed_secret(connection, &all, version).await {
            Ok(true) => return Ok(()),
            Ok(false) => {}
            Err(_) => return Err(Box::new(down())),
        }
    }
    Err(Box::new(down()))
}

/// A `YYYY-MM-DD` date.
fn date_ok(d: &str) -> bool {
    let parts: Vec<&str> = d.split('-').collect();
    let number = |s: &str, len: usize| {
        (s.len() == len && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
    };
    matches!(parts[..], [y, m, d]
        if number(y, 4).is_some()
            && number(m, 2).is_some_and(|m| (1..=12).contains(&m))
            && number(d, 2).is_some_and(|d| (1..=31).contains(&d)))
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

/// What the cache says of a connection's secret at `version`.
pub(crate) struct Standing {
    pub(crate) sealed_to: BTreeSet<String>,
    /// A key retired by force could read it.
    pub(crate) exposed: bool,
    pub(crate) expires: Option<String>,
    opened_by: BTreeSet<String>,
}

/// How the connection's secret at `version` stands, when the cache holds it.
pub(crate) async fn standing<B: Broker>(
    tracker: &Tracker<B>,
    connection: &Key,
    version: u64,
) -> Option<Standing> {
    let (all, _) = tracker
        .sealed_secret::<Sealed>(connection)
        .await
        .ok()
        .flatten()?;
    all.at(version)?;
    Some(Standing {
        sealed_to: all.recipients(version),
        exposed: all.exposed.contains_key(&version),
        expires: all.expires.get(&version).cloned(),
        opened_by: all.opened_by(version),
    })
}

/// A pasted secret of a worker group, as the org log has it.
pub(crate) struct Pasted {
    pub(crate) name: Key,
    pub(crate) version: u64,
}

/// The connections of `group` whose secret was pasted. A token tied to a
/// vendor sees only that vendor's.
pub(crate) fn pasted_in(
    s: &OrgState,
    team: &TeamName,
    group: &Key,
    tied: Option<&str>,
) -> Vec<Pasted> {
    s.connections_in(team)
        .filter(|(n, c)| c.group == *group && c.secret.as_deref() == Some(&sealed_ref(n)))
        .filter(|(_, c)| tied.is_none_or(|v| v == c.vendor))
        .map(|(n, c)| Pasted {
            name: n.clone(),
            version: c.secret_version,
        })
        .collect()
}

/// What the config answer says about a group's pasted secrets: the keys each
/// is sealed to, and those a worker is to seal again, because the group's
/// active keys are no longer the ones it is sealed to.
pub(crate) async fn for_config<B: Broker>(
    tracker: &Tracker<B>,
    pasted: Vec<Pasted>,
    keys: &[(String, String)],
) -> (BTreeMap<Key, BTreeSet<String>>, Vec<Value>) {
    let active: BTreeSet<String> = keys.iter().map(|(id, _)| id.clone()).collect();
    let mut sealed_to = BTreeMap::new();
    let mut reseal = Vec::new();
    for p in pasted {
        let Ok(Some((mut all, _))) = tracker.sealed_secret::<Sealed>(&p.name).await else {
            continue;
        };
        if all.at(p.version).is_none() {
            continue;
        }
        let to = all.recipients(p.version);
        sealed_to.insert(p.name.clone(), to.clone());
        if active.is_empty() || to == active {
            continue;
        }
        // An entry pasted before re-sealing has no challenge yet.
        if all.challenge_key().is_none() {
            let drawn = update(tracker, &p.name, |s| Ok(s.draw_challenge())).await;
            match tracker.sealed_secret::<Sealed>(&p.name).await {
                Ok(Some((s, _))) if drawn.is_ok() => all = s,
                _ => continue,
            }
        }
        let Some(challenge) = all.challenge_key() else {
            continue;
        };
        let keys: Vec<Value> = keys
            .iter()
            .map(|(id, public)| json!({ "id": id, "public": public }))
            .collect();
        reseal.push(json!({
            "connection": p.name,
            "version": p.version,
            "challenge": challenge.public().to_base64(),
            "keys": keys,
        }));
    }
    (sealed_to, reseal)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SecretBody {
    envelope: Envelope,
    /// The GitHub App the pasted private key belongs to. None for a token.
    #[serde(default)]
    app: Option<ConnectionApp>,
    /// The day the pasted credential stops working, `YYYY-MM-DD`.
    #[serde(default)]
    expires: Option<String>,
}

/// `PUT /v1/teams/{team}/connections/{name}/secret`
/// `{envelope, app?, expires?}`. Org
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
    if b.expires.as_deref().is_some_and(|d| !date_ok(d)) {
        return refused(
            StatusCode::BAD_REQUEST,
            "an expiry is a date, YYYY-MM-DD",
            "invalid",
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
    let stored = update(&tracker, &name, |all| {
        // A version past the log's is left from a paste whose record did not
        // land; this one takes its place.
        all.versions.retain(|e| e.version < next);
        all.prune();
        all.versions.push(b.envelope.clone());
        if let Some(d) = &b.expires {
            all.expires.insert(next, d.clone());
        }
        all.draw_challenge();
        let drop = all.versions.len().saturating_sub(KEPT_VERSIONS);
        all.versions.drain(..drop);
        Ok(true)
    })
    .await;
    if let Err(res) = stored {
        return *res;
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
    let read = view(&who, |s| {
        (
            key_rows(s, &who.team, &group),
            pasted_in(s, &who.team, &group, None),
        )
    });
    let (mut keys, pasted) = match read {
        Ok(x) => x,
        Err(res) => return *res,
    };
    // The connections whose current secret each key was ever sealed to: what
    // is to be rotated at the vendor if that key leaks. Null when the cache
    // cannot say.
    let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
        return team_unavailable();
    };
    let mut opened = Vec::new();
    for p in pasted {
        match tracker.sealed_secret::<Sealed>(&p.name).await {
            Ok(Some((all, _))) => opened.push((p.name, all.opened_by(p.version))),
            Ok(None) => {}
            Err(_) => return down(),
        }
    }
    for k in &mut keys {
        let id = k["id"].as_str().unwrap_or_default().to_owned();
        let names: Vec<&Key> = opened
            .iter()
            .filter(|(_, by)| by.contains(&id))
            .map(|(n, _)| n)
            .collect();
        k["opens"] = json!(names);
    }
    Json(json!({ "group": group, "keys": keys })).into_response()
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
    let read = view(&who, |s| {
        let active = active_keys(s, &who.team, &group);
        (active, pasted_in(s, &who.team, &group, None))
    });
    let (mut others, pasted) = match read {
        Ok(x) => x,
        Err(res) => return *res,
    };
    let known = others.remove(id.as_str());
    if known && !pasted.is_empty() {
        let Some(tracker) = app.teams.find(&who.team).and_then(|t| t.tracker()) else {
            return team_unavailable();
        };
        if force {
            // Marked before the record, so a retirement never lands without
            // the list of what to rotate.
            for p in pasted {
                let marked = update(&tracker, &p.name, |all| {
                    let read = all.opened_by(p.version).contains(id.as_str());
                    if read {
                        all.exposed
                            .entry(p.version)
                            .or_default()
                            .insert(id.as_str().to_owned());
                    }
                    Ok(read)
                })
                .await;
                if let Err(res) = marked {
                    return *res;
                }
            }
        } else {
            let mut stranded = Vec::new();
            for p in pasted {
                let to = standing(&tracker, &p.name, p.version)
                    .await
                    .map(|s| s.sealed_to)
                    .unwrap_or_default();
                if !to.iter().any(|k| others.contains(k)) {
                    stranded.push(p.name);
                }
            }
            if !stranded.is_empty() {
                let names: Vec<&str> = stranded.iter().map(Key::as_str).collect();
                return refused(
                    StatusCode::CONFLICT,
                    &format!(
                        "no other active key can open the secret of {}; wait for a worker to re-seal it, paste it again after adding a key, or retire with force",
                        names.join(", ")
                    ),
                    "last_key",
                );
            }
        }
    }
    let record = OrgRecord::IngestKeyRetired {
        team: who.team.clone(),
        group,
        key: id,
    };
    write(&who, record).await
}

/// A worker's re-seal of a connection's secret.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Reseal {
    envelope: Envelope,
    /// The id of the worker's own key.
    key: String,
    /// [`reseal_proof`] of the envelope with that key.
    proof: String,
}

impl Reseal {
    pub(crate) fn envelope(&self) -> &Envelope {
        &self.envelope
    }
}

/// Takes a re-seal of `connection`'s secret at `version`: the same version,
/// sealed to exactly the group's `keys` (id and public key), from a worker
/// that shows it holds one of those the secret is sealed to already.
pub(crate) async fn reseal<B: Broker>(
    tracker: &Tracker<B>,
    connection: &Key,
    version: u64,
    keys: &[(String, String)],
    b: &Reseal,
) -> Result<(), Box<Response>> {
    let no = |status, message: &str, why| Err(Box::new(refused(status, message, why)));
    let active: BTreeSet<String> = keys.iter().map(|(id, _)| id.clone()).collect();
    let to = recipients(&b.envelope);
    if b.envelope.version != version {
        return no(
            StatusCode::CONFLICT,
            "the connection's secret changed meanwhile",
            "stale_version",
        );
    }
    if to != active {
        return no(
            StatusCode::CONFLICT,
            "the secret is not sealed to exactly the group's active keys",
            "recipients_changed",
        );
    }
    let public = keys
        .iter()
        .find(|(id, _)| *id == b.key)
        .and_then(|(_, p)| PublicKey::from_base64(p).ok());
    let Some(public) = public else {
        return no(
            StatusCode::FORBIDDEN,
            "that is not an active key of the group",
            "not_a_holder",
        );
    };
    update(tracker, connection, |all| {
        let Some(at) = all.versions.iter().position(|e| e.version == version) else {
            return no(
                StatusCode::NOT_FOUND,
                "no secret is kept at that version",
                "unknown_version",
            )
            .map(|()| false);
        };
        let proven = all
            .challenge_key()
            .and_then(|c| reseal_proof(&c, &public, &b.envelope))
            .is_some_and(|want| same(want.as_bytes(), b.proof.as_bytes()));
        let old = recipients(&all.versions[at]);
        if !proven || !old.contains(&b.key) {
            return no(
                StatusCode::FORBIDDEN,
                "only a worker holding a key the secret is sealed to may re-seal it",
                "not_a_holder",
            )
            .map(|()| false);
        }
        if all.versions[at].team != b.envelope.team {
            return no(
                StatusCode::BAD_REQUEST,
                "the secret was sealed for another team",
                "bad_envelope",
            )
            .map(|()| false);
        }
        all.ever.entry(version).or_default().extend(old);
        all.versions[at] = b.envelope.clone();
        // An older version a retired key can open goes too.
        all.versions
            .retain(|e| e.version == version || recipients(e).is_subset(&active));
        Ok(true)
    })
    .await
}

/// Compares without stopping at the first difference.
fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0, |d, (x, y)| d | (x ^ y)) == 0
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
