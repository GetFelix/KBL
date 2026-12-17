//! Saving a doc as a pull request (docs/design/spec-editor.md#saving-as-a-pull-request):
//! `docs/save` keeps the text in memory and sends the browser to GitHub, and
//! the callback, where GitHub sends it back, makes the commit and the pull
//! request with the person's own token. A save from a desktop or phone app
//! gets a one-time start link instead, which the app opens in the system
//! browser (docs/design/native-sign-in.md#saving). All answer 404 when saving
//! is not configured.

use axum::extract::{Query, State};
use kbl_core::artifact::ArtifactId;
use kbl_core::org::Role;
use kbl_core::work::{SaveCode, SaveMode};

use super::auth::{add_cookie, cookie, found, no_store, read_cookie};
use super::features::role_of;
use super::*;
use crate::saves::github::Failure;
use crate::saves::github::Job;
use crate::saves::{Ask, CALLBACK_PATH, MAX_TEXT, NotStarted, Pending, START_PATH, Saves};
use crate::tracker::saves::SaveAsk;

/// Binds a save to the browser that started it, so an authorize link sent to
/// someone else cannot finish it.
const SAVE_COOKIE: &str = "kbl_save";

fn save_off() -> Response {
    refused(
        StatusCode::NOT_FOUND,
        "saving a doc as a pull request is not configured on this tracker",
        "save_off",
    )
}

/// A commit id as the fold takes one.
fn commit_id(s: &str) -> bool {
    s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SaveBody {
    feature: ItemId,
    doc: u32,
    /// The commit the draft was based on: the doc's read commit for a new
    /// pull request, the head of the person's own one for an update.
    base: String,
    text: String,
    mode: SaveMode,
    /// The dashboard path to come back to.
    #[serde(rename = "return")]
    return_to: Option<String>,
    /// From a desktop or phone app: answer a start link, set no cookie.
    #[serde(default)]
    app: bool,
}

/// Starts a save: checks it against the fold and the limits, keeps the text
/// in memory and answers the URL to send the browser to. Writes nothing.
pub(super) async fn save<B: Broker>(
    call: Call<B>,
    headers: HeaderMap,
    Json(b): Json<SaveBody>,
) -> Response {
    let (person, role) = match role_of(&call, &headers) {
        Ok(found) => found,
        Err(res) => return *res,
    };
    // Refused before anything is kept.
    if role < Role::Triager {
        return reply(Err(Error::Forbidden {
            why: "triager_required".into(),
        }));
    }
    let Some(saves) = call.teams.saves().cloned() else {
        return save_off();
    };
    if b.text.len() > MAX_TEXT {
        return reply(Err(Error::Invalid(format!(
            "the text is {} bytes; a save takes at most {MAX_TEXT}",
            b.text.len()
        ))));
    }
    if !commit_id(&b.base) {
        return reply(Err(Error::Invalid(
            "base must be a commit id: 40 lowercase hex digits".into(),
        )));
    }
    let org_admin = bearer(&headers).is_some_and(|t| call.teams.org_admin(t).is_some());
    let ask = SaveAsk {
        person: &person,
        role,
        feature: &b.feature,
        doc: b.doc,
        base: &b.base,
        mode: b.mode,
    };
    if let Err(e) = call.tracker().doc_save_check(&ask).await {
        return reply(Err(e));
    }
    sweep(&saves, &call, &b.feature).await;
    let team = call.team.name().clone();
    let digest = ArtifactId::of(b.text.as_bytes()).as_str().to_owned();
    let started = saves.start(Ask {
        team,
        feature: b.feature,
        doc: b.doc,
        person,
        org_admin,
        base: b.base,
        mode: b.mode,
        digest: digest.clone(),
        text: b.text,
        return_to: crate::auth::safe_return(b.return_to.as_deref().unwrap_or("/")),
        app: b.app,
    });
    match started {
        Ok(ref s) if let Some(ticket) = &s.ticket => no_store(
            Json(json!({
                "start_url": format!("{}{START_PATH}?ticket={ticket}", saves.settings.public_url),
                "digest": digest,
            }))
            .into_response(),
        ),
        Ok(s) => {
            let mut res = Json(json!({ "authorize_url": s.authorize_url })).into_response();
            add_cookie(&mut res, &binding_cookie(&saves, &s.binding));
            no_store(res)
        }
        Err(NotStarted::Limited(after)) => {
            let mut res = refused(
                StatusCode::TOO_MANY_REQUESTS,
                "too many saves: wait a little and save again",
                "rate_limited",
            );
            if let Ok(v) = HeaderValue::from_str(&after.max(1).to_string()) {
                res.headers_mut().insert(header::RETRY_AFTER, v);
            }
            res
        }
        Err(NotStarted::Busy) => refused(
            StatusCode::SERVICE_UNAVAILABLE,
            "too many saves are waiting on GitHub; save again in a few minutes",
            "save_busy",
        ),
    }
}

fn binding_cookie(saves: &Saves, value: &str) -> String {
    let age = if value.is_empty() {
        0
    } else {
        crate::saves::PENDING_SECS
    };
    cookie(
        SAVE_COOKIE,
        value,
        CALLBACK_PATH,
        age,
        "Lax",
        saves.settings.secure(),
    )
}

/// Ends as `expired` the saves of `feature` that no request here is running:
/// their text and token went with a restart. Best effort; a read still answers.
pub(super) async fn sweep<B: Broker>(saves: &Saves, call: &Call<B>, feature: &ItemId) {
    let team = call.team.name().clone();
    let running = |a: u32| saves.is_running(&team, feature, a);
    let _ = call.tracker().doc_saves_sweep(feature, &running).await;
}

#[derive(Deserialize)]
pub(super) struct StartQuery {
    ticket: Option<String>,
}

/// An app's start link, opened in the system browser: once and within two
/// minutes, sets the binding cookie on this browser and sends it to GitHub.
pub(super) async fn start<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Query(q): Query<StartQuery>,
) -> Response {
    let Some(saves) = app.teams.saves().cloned() else {
        return save_off();
    };
    match q.ticket.as_deref().and_then(|t| saves.redeem(t)) {
        Some((authorize_url, binding)) => {
            let mut res = found(&authorize_url);
            add_cookie(&mut res, &binding_cookie(&saves, &binding));
            res
        }
        None => page(
            StatusCode::GONE,
            "This save link has expired or was used already. Save again from KBL.",
        ),
    }
}

#[derive(Deserialize)]
pub(super) struct CallbackQuery {
    code: Option<String>,
    state: Option<String>,
    error: Option<String>,
}

/// Where GitHub sends the browser back. Every answer is a 302 to the
/// dashboard, with `saved` set to the save's number or `save_error` to its
/// code; an app's save ends on a page instead, and the app reads the outcome
/// from the log.
pub(super) async fn callback<B: Broker>(
    State(app): State<Arc<App<B>>>,
    Query(q): Query<CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let Some(saves) = app.teams.saves().cloned() else {
        return save_off();
    };
    let taken = q
        .state
        .as_deref()
        .and_then(|s| saves.take(s, read_cookie(&headers, SAVE_COOKIE)));
    let mut res = match taken {
        None => back(&saves, "/", Err(SaveCode::Expired)),
        Some((p, verifier)) => {
            let (to, from_app) = (p.return_to.clone(), p.app);
            let ended = match (q.code, q.error) {
                (Some(code), None) => finish(&app, &saves, p, &code, &verifier).await,
                _ => Err(SaveCode::Refused),
            };
            if from_app {
                done_page(ended)
            } else {
                back(&saves, &to, ended)
            }
        }
    };
    add_cookie(&mut res, &binding_cookie(&saves, ""));
    res
}

/// Trades the code, writes the request as the person, saves to GitHub as
/// them and writes how it ended. Answers the save's number, or the code the
/// browser is told. The token and the text are dropped on return.
async fn finish<B: Broker>(
    app: &App<B>,
    saves: &Saves,
    p: Pending,
    code: &str,
    verifier: &str,
) -> Result<u32, SaveCode> {
    let redirect_uri = saves.settings.redirect_uri();
    let token = saves
        .github
        .exchange(code, verifier, &redirect_uri)
        .await
        .map_err(|f| f.code)?;
    // A start link can be opened in anyone's browser, so for an app's save
    // the GitHub account must be the person's own.
    let account = if p.app {
        match saves.github.primary_email(&token).await {
            Ok(email) if app.teams.still_has(&p.person, &email) => Ok(()),
            Ok(_) => Err(Failure {
                code: SaveCode::NoAccess,
                why: "the GitHub account that authorized the save is not the person's".into(),
            }),
            Err(f) => Err(f),
        }
    } else {
        Ok(())
    };
    let team = app.teams.find(&p.team).ok_or(SaveCode::Refused)?;
    let tracker = team.tracker().ok_or(SaveCode::Refused)?;
    // The grant may have gone in the minutes at GitHub.
    let role = if p.org_admin {
        Some(Role::OrgAdmin)
    } else {
        match app.teams.org() {
            Some(o) => o.org.role_in(team.name(), &p.person),
            None => team.has_file_person(&p.person).then_some(Role::OrgAdmin),
        }
    };
    let role = role.ok_or(SaveCode::Refused)?;
    if !saves.run(&p.team, &p.feature, p.doc) {
        return Err(SaveCode::Conflict);
    }
    let ended = run(&tracker, saves, &p, role, &token, account).await;
    saves.done(&p.team, &p.feature, p.doc);
    ended
}

async fn run<B: Broker>(
    tracker: &Tracker<B>,
    saves: &Saves,
    p: &Pending,
    role: Role,
    token: &str,
    account: Result<(), Failure>,
) -> Result<u32, SaveCode> {
    let ask = SaveAsk {
        person: &p.person,
        role,
        feature: &p.feature,
        doc: p.doc,
        base: &p.base,
        mode: p.mode,
    };
    let (request, target) = tracker
        .doc_save_begin(&ask, &p.digest)
        .await
        .map_err(|e| match e {
            Error::Refused { why } if why == "conflict" => SaveCode::Conflict,
            _ => SaveCode::Refused,
        })?;
    let job = Job {
        target: &target,
        mode: p.mode,
        base: &p.base,
        text: &p.text,
        title: format!("Update {}", target.path),
        message: format!(
            "Update {}\n\nEdited in KBL by {} for feature {}.",
            target.path, p.person, p.feature
        ),
        body: format!(
            "Edited in KBL by {} for feature `{}`.\n\nThe doc is `{}`; review the change here before it merges.",
            p.person, p.feature, target.path
        ),
    };
    // Refused after the request is written, so the log, which an app's save
    // follows, says how it ended.
    let saved = match account {
        Ok(()) => saves.github.save(token, &job).await,
        Err(f) => Err(f),
    };
    let outcome = match &saved {
        Ok((pr, head)) => Ok((pr.clone(), head.clone())),
        Err(f) => Err((f.code, f.why.clone())),
    };
    // Once the outcome is on the log, the fold has it; if it is not, the
    // save stays pending and the next read ends it as expired.
    tracker
        .doc_save_end(&p.feature, request, outcome)
        .await
        .map_err(|_| SaveCode::Expired)?;
    saved.map(|_| request).map_err(|f| f.code)
}

/// The page an app's save ends on, in the browser the start link opened.
fn done_page(ended: Result<u32, SaveCode>) -> Response {
    match ended {
        Ok(request) => page(
            StatusCode::OK,
            &format!(
                "Saved: request {request} is a pull request on GitHub now. You can close this tab and go back to KBL."
            ),
        ),
        Err(code) => page(
            StatusCode::OK,
            &format!(
                "The save did not go through ({}). You can close this tab and go back to KBL.",
                code.as_str()
            ),
        ),
    }
}

/// A plain page with one fixed sentence: no script, no input of anyone's.
fn page(status: StatusCode, text: &str) -> Response {
    let html = format!(
        "<!doctype html><html lang=\"en\"><meta charset=\"utf-8\"><title>KBL</title><p>{text}</p></html>"
    );
    let mut res = (
        status,
        [(header::CONTENT_TYPE, "text/html; charset=utf-8")],
        html,
    )
        .into_response();
    res.headers_mut().insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static("default-src 'none'"),
    );
    no_store(res)
}

/// A 302 to the dashboard's `path`, with what became of the save.
fn back(saves: &Saves, path: &str, ended: Result<u32, SaveCode>) -> Response {
    let (path, fragment) = match path.split_once('#') {
        Some((p, f)) => (p, Some(f)),
        None => (path, None),
    };
    let sep = if path.contains('?') { '&' } else { '?' };
    let said = match ended {
        Ok(request) => format!("saved={request}"),
        Err(code) => format!("save_error={}", code.as_str()),
    };
    let mut to = format!("{}{path}{sep}{said}", saves.settings.dashboard_url);
    if let Some(f) = fragment {
        to.push('#');
        to.push_str(f);
    }
    found(&to)
}
