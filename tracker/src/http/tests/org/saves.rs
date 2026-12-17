//! Saving a doc as a pull request against a fake GitHub served on a loopback
//! port: the App's code exchange, the git data API and pull requests, as the
//! person whose token the exchange gave.

use std::collections::HashMap;
use std::sync::atomic::AtomicU64;

use axum::extract::{Path as AxPath, RawForm, RawQuery};
use axum::response::Response as AxResponse;
use base64::Engine as _;
use reqwest::Url;

use super::docs::{COMMIT, DIGEST, app_at_31, app_at_31_with, docs_of, link_body};
use super::*;
use crate::saves::{SaveSettings, Saves};

const SECRET: &str = "app-s3cret";
const DASHBOARD: &str = "http://127.0.0.1:8790";
const TEXT: &str = "openapi: 3.1.0\ninfo:\n  title: Orders, edited\n";

/// The person's user token, built at run time so no secret scanner mistakes
/// this file for a leak.
fn token() -> String {
    format!("ghu_{}", "t".repeat(36))
}

/// What the fake GitHub holds and saw.
#[derive(Default)]
struct Gh {
    /// Codes the authorize step handed out, with their PKCE challenge.
    codes: StdMutex<HashMap<String, String>>,
    refuse_exchange: AtomicBool,
    no_push: AtomicBool,
    exchanges: AtomicU64,
    refs: StdMutex<HashMap<String, String>>,
    /// Commit ids and their parent.
    commits: StdMutex<HashMap<String, Option<String>>>,
    blobs: StdMutex<Vec<String>>,
    trees: StdMutex<Vec<Value>>,
    made_commits: StdMutex<Vec<Value>>,
    pulls: StdMutex<Vec<Value>>,
    /// What `/user/emails` answers; null answers 403, as without the App's
    /// email permission.
    emails: StdMutex<Value>,
    next: AtomicU64,
}

impl Gh {
    fn new_sha(&self) -> String {
        format!(
            "{:040x}",
            0xabc000 + self.next.fetch_add(1, Ordering::SeqCst)
        )
    }
}

fn form(body: &[u8]) -> HashMap<String, String> {
    let text = std::str::from_utf8(body).unwrap();
    Url::parse(&format!("http://x/?{text}"))
        .unwrap()
        .query_pairs()
        .into_owned()
        .collect()
}

fn authorized(headers: &HeaderMap) -> bool {
    headers
        .get("authorization")
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v == format!("Bearer {}", token()))
}

fn gh_status(status: StatusCode) -> AxResponse {
    (status, Json(json!({"message": "no"}))).into_response()
}

async fn serve_github() -> (Arc<Gh>, String) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let gh = Arc::new(Gh::default());
    gh.commits.lock().unwrap().insert(COMMIT.into(), None);
    let state = gh.clone();
    let app = Router::new()
        .route(
            "/login/oauth/access_token",
            post(
                |State(gh): State<Arc<Gh>>, RawForm(body): RawForm| async move {
                    gh.exchanges.fetch_add(1, Ordering::SeqCst);
                    let f = form(&body);
                    let challenge = gh.codes.lock().unwrap().remove(&f["code"]);
                    let proved = challenge.is_some_and(|c| {
                        crate::auth::jwt::b64(
                            ring::digest::digest(
                                &ring::digest::SHA256,
                                f["code_verifier"].as_bytes(),
                            )
                            .as_ref(),
                        ) == c
                    });
                    if gh.refuse_exchange.load(Ordering::SeqCst)
                        || !proved
                        || f["client_secret"] != SECRET
                        || f["client_id"] != "Iv1.kbl"
                    {
                        return Json(json!({"error": "bad_verification_code"}));
                    }
                    Json(json!({"access_token": token(), "token_type": "bearer"}))
                },
            ),
        )
        .route(
            "/user/emails",
            get(|State(gh): State<Arc<Gh>>, headers: HeaderMap| async move {
                let emails = gh.emails.lock().unwrap().clone();
                if !authorized(&headers) || emails.is_null() {
                    return gh_status(StatusCode::FORBIDDEN);
                }
                Json(emails).into_response()
            }),
        )
        .route(
            "/repos/{o}/{r}",
            get(|State(gh): State<Arc<Gh>>, headers: HeaderMap| async move {
                if !authorized(&headers) {
                    return gh_status(StatusCode::UNAUTHORIZED);
                }
                let push = !gh.no_push.load(Ordering::SeqCst);
                Json(json!({"default_branch": "main", "permissions": {"push": push, "pull": true}}))
                    .into_response()
            }),
        )
        .route(
            "/repos/{o}/{r}/git/ref/{*rest}",
            get(
                |State(gh): State<Arc<Gh>>,
                 AxPath((_, _, rest)): AxPath<(String, String, String)>| async move {
                    match gh.refs.lock().unwrap().get(&rest) {
                        Some(sha) => {
                            Json(json!({"ref": format!("refs/{rest}"), "object": {"sha": sha}}))
                                .into_response()
                        }
                        None => gh_status(StatusCode::NOT_FOUND),
                    }
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/commits/{sha}",
            get(
                |State(gh): State<Arc<Gh>>,
                 AxPath((_, _, sha)): AxPath<(String, String, String)>| async move {
                    if gh.commits.lock().unwrap().contains_key(&sha) {
                        Json(json!({"sha": sha, "tree": {"sha": "e".repeat(40)}})).into_response()
                    } else {
                        gh_status(StatusCode::NOT_FOUND)
                    }
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/blobs",
            post(
                |State(gh): State<Arc<Gh>>, Json(b): Json<Value>| async move {
                    let bytes = base64::engine::general_purpose::STANDARD
                        .decode(b["content"].as_str().unwrap())
                        .unwrap();
                    gh.blobs
                        .lock()
                        .unwrap()
                        .push(String::from_utf8(bytes).unwrap());
                    Json(json!({"sha": gh.new_sha()}))
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/trees",
            post(
                |State(gh): State<Arc<Gh>>, Json(b): Json<Value>| async move {
                    gh.trees.lock().unwrap().push(b);
                    Json(json!({"sha": gh.new_sha()}))
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/commits",
            post(
                |State(gh): State<Arc<Gh>>, Json(b): Json<Value>| async move {
                    let sha = gh.new_sha();
                    let parent = b["parents"][0].as_str().map(str::to_owned);
                    gh.commits.lock().unwrap().insert(sha.clone(), parent);
                    gh.made_commits.lock().unwrap().push(b);
                    Json(json!({"sha": sha}))
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/refs",
            post(
                |State(gh): State<Arc<Gh>>, Json(b): Json<Value>| async move {
                    let name = b["ref"]
                        .as_str()
                        .unwrap()
                        .trim_start_matches("refs/")
                        .to_owned();
                    let mut refs = gh.refs.lock().unwrap();
                    if refs.contains_key(&name) {
                        return gh_status(StatusCode::UNPROCESSABLE_ENTITY);
                    }
                    refs.insert(name, b["sha"].as_str().unwrap().to_owned());
                    Json(json!({})).into_response()
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/git/refs/{*rest}",
            axum::routing::patch(
                |State(gh): State<Arc<Gh>>,
                 AxPath((_, _, rest)): AxPath<(String, String, String)>,
                 Json(b): Json<Value>| async move {
                    let sha = b["sha"].as_str().unwrap().to_owned();
                    let parent = gh.commits.lock().unwrap().get(&sha).cloned().flatten();
                    let mut refs = gh.refs.lock().unwrap();
                    // Not a fast-forward of the branch: refused, as GitHub does without force.
                    if refs.get(&rest).is_none() || refs.get(&rest) != parent.as_ref() {
                        return gh_status(StatusCode::UNPROCESSABLE_ENTITY);
                    }
                    refs.insert(rest, sha);
                    Json(json!({})).into_response()
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/pulls/{n}",
            get(
                |State(gh): State<Arc<Gh>>, AxPath((_, _, n)): AxPath<(String, String, usize)>| async move {
                    let pulls = gh.pulls.lock().unwrap();
                    match n.checked_sub(7).and_then(|i| pulls.get(i)) {
                        Some(p) => Json(json!({
                            "state": p.get("state").cloned().unwrap_or(json!("open")),
                            "head": {"ref": p["head"]},
                        }))
                        .into_response(),
                        None => gh_status(StatusCode::NOT_FOUND),
                    }
                },
            ),
        )
        .route(
            "/repos/{o}/{r}/pulls",
            get(
                |State(gh): State<Arc<Gh>>, RawQuery(q): RawQuery| async move {
                    let q = form(q.unwrap_or_default().as_bytes());
                    let head = q["head"]
                        .split_once(':')
                        .map(|(_, b)| b.to_owned())
                        .unwrap();
                    let open: Vec<Value> = gh
                        .pulls
                        .lock()
                        .unwrap()
                        .iter()
                        .filter(|p| p["head"] == head.as_str())
                        .cloned()
                        .collect();
                    Json(json!(open))
                },
            )
            .post(
                |State(gh): State<Arc<Gh>>, Json(mut b): Json<Value>| async move {
                    let mut pulls = gh.pulls.lock().unwrap();
                    b["html_url"] =
                        json!(format!("https://github.com/o/r/pull/{}", pulls.len() + 7));
                    pulls.push(b.clone());
                    Json(b)
                },
            ),
        )
        .with_state(state);
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    (gh, url)
}

fn settings(github: &str) -> SaveSettings {
    let text = json!({
        "client_id": "Iv1.kbl",
        "client_secret_file": "secret",
        "public_url": DASHBOARD,
        "web_url": github,
        "api_url": github,
    });
    SaveSettings::parse(&text.to_string(), &|_| Ok(format!("{SECRET}\n"))).unwrap()
}

/// A team with saving on, its feature's doc 1 linked and read at `COMMIT`.
struct Setup {
    o: OrgApp,
    f: String,
    gh: Arc<Gh>,
    saves: Arc<Saves>,
    now: Arc<AtomicU64>,
}

async fn setup() -> Setup {
    let (gh, url) = serve_github().await;
    let now = Arc::new(AtomicU64::new(1_000_000));
    let clock = now.clone();
    let saves = Arc::new(Saves::with_clock(
        settings(&url),
        Arc::new(move || clock.load(Ordering::SeqCst)),
    ));
    let (o, f, _, _) = app_at_31_with(Some(saves.clone())).await;
    o.broker("default").keeps.store(true, Ordering::SeqCst);
    let (status, body) = call(
        &o.app,
        "/v1/work/features/docs/link",
        Some("tok-ann"),
        link_body(&f, "api/a.yaml"),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let read = json!({"record": {"kind": "doc_read", "item": f, "a": 1, "commit": COMMIT, "digest": DIGEST, "bytes": 3, "summary": {"ops": []}}});
    let (status, body) = call(&o.app, "/v1/ingest/records", Some("tok-i1"), read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    Setup {
        o,
        f,
        gh,
        saves,
        now,
    }
}

fn save_body(f: &str, base: &str, mode: &str) -> Value {
    json!({"feature": f, "doc": 1, "base": base, "text": TEXT, "mode": mode, "return": "/?feature=x#docs"})
}

/// A `docs/save` call: its status, body and the binding cookie it set.
async fn start(app: &Router, token: &str, body: Value) -> (StatusCode, Value, Option<String>) {
    let req = Request::post("/v1/work/features/docs/save")
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Body::from(body.to_string()))
        .unwrap();
    let res = app.clone().oneshot(req).await.unwrap();
    let status = res.status();
    let cookie = res
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if let Some(c) = &cookie {
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Lax"), "{c}");
        assert!(c.contains("Path=/v1/docs/save/callback"), "{c}");
    }
    let binding = cookie.and_then(|c| {
        c.split(';')
            .next()
            .and_then(|kv| kv.strip_prefix("kbl_save="))
            .map(str::to_owned)
    });
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        binding,
    )
}

/// The authorize URL's state, after the fake GitHub hands out `code` for it.
fn authorize(gh: &Gh, url: &str, code: &str) -> String {
    let url = Url::parse(url).unwrap();
    assert_eq!(url.path(), "/login/oauth/authorize");
    let q: HashMap<String, String> = url.query_pairs().into_owned().collect();
    assert_eq!(q["client_id"], "Iv1.kbl");
    assert_eq!(
        q["redirect_uri"],
        format!("{DASHBOARD}/v1/docs/save/callback")
    );
    assert_eq!(q["code_challenge_method"], "S256");
    gh.codes
        .lock()
        .unwrap()
        .insert(code.into(), q["code_challenge"].clone());
    q["state"].clone()
}

/// GitHub sending the browser back: the status and where it goes next.
async fn back(app: &Router, query: &str, binding: Option<&str>) -> (StatusCode, String) {
    let mut req = Request::get(format!("/v1/docs/save/callback?{query}"));
    if let Some(b) = binding {
        req = req.header("cookie", format!("kbl_save={b}"));
    }
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let to = res
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    (res.status(), to)
}

/// A whole save by `token`: start, authorize, come back. Where the browser lands.
async fn save(s: &Setup, token: &str, base: &str, mode: &str, code: &str) -> String {
    let (status, body, binding) = start(&s.o.app, token, save_body(&s.f, base, mode)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = authorize(&s.gh, body["authorize_url"].as_str().unwrap(), code);
    let (status, to) = back(
        &s.o.app,
        &format!("code={code}&state={state}"),
        binding.as_deref(),
    )
    .await;
    assert_eq!(status, StatusCode::FOUND);
    to
}

fn logged(o: &OrgApp) -> Vec<String> {
    o.broker("default")
        .log
        .lock()
        .unwrap()
        .iter()
        .map(|(_, p)| String::from_utf8_lossy(p).into_owned())
        .collect()
}

fn doc1(docs: &Value) -> &Value {
    &docs["docs"][0]
}

#[tokio::test]
async fn a_new_pull_request_is_made_as_the_person_and_the_text_and_token_stay_off_the_log() {
    let capture = kbl_trace::capture();
    let s = setup().await;
    let viewer = &docs_of(&s.o.app, &s.f).await["viewer"];
    assert_eq!(
        (viewer["save"].as_bool(), &viewer["save_off"]),
        (Some(true), &Value::Null)
    );
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-1").await;
    assert_eq!(to, format!("{DASHBOARD}/?feature=x&saved=1#docs"));

    let docs = docs_of(&s.o.app, &s.f).await;
    let doc = doc1(&docs);
    assert_eq!(doc["save"]["state"], "saved", "{doc}");
    assert_eq!(doc["save"]["by"], "tri");
    assert_eq!(doc["save"]["mode"], "new_pr");
    assert_eq!(doc["save"]["pr"], "https://github.com/o/r/pull/7");
    assert_eq!(doc["pr"]["by"], "tri");
    let head = doc["pr"]["head"].as_str().unwrap().to_owned();

    // One commit of the text on top of the read commit, on the doc's branch.
    assert_eq!(*s.gh.blobs.lock().unwrap(), vec![TEXT.to_owned()]);
    assert_eq!(
        s.gh.trees.lock().unwrap()[0]["tree"][0]["path"],
        "api/a.yaml"
    );
    let commit = &s.gh.made_commits.lock().unwrap()[0];
    assert_eq!(commit["parents"], json!([COMMIT]));
    let branch = format!("heads/kbl/{}/1-api-a-yaml", s.f);
    assert_eq!(s.gh.refs.lock().unwrap().get(&branch), Some(&head));
    let pull = s.gh.pulls.lock().unwrap()[0].clone();
    assert_eq!(pull["title"], "Update api/a.yaml");
    assert_eq!(pull["base"], "main");
    let body = pull["body"].as_str().unwrap();
    assert!(
        body.contains("Edited in KBL by tri") && body.contains(&s.f),
        "{body}"
    );
    assert!(
        !body.contains("Orders, edited"),
        "the pull request's body carries the text"
    );

    // The request is the person's, the outcome the tracker's; neither has the text or the token.
    let log = logged(&s.o);
    let requested = log
        .iter()
        .find(|p| p.contains("doc_save_requested"))
        .unwrap();
    assert!(requested.contains("\"tri\""), "{requested}");
    let digest = kbl_core::artifact::ArtifactId::of(TEXT.as_bytes());
    assert!(requested.contains(digest.as_str()), "{requested}");
    assert!(log.iter().any(|p| p.contains("doc_saved")));
    for p in &log {
        assert!(
            !p.contains("Orders, edited") && !p.contains(&token()),
            "{p}"
        );
        assert!(!p.contains("code-1"), "{p}");
    }
    let spans = capture.finished();
    assert!(
        spans
            .iter()
            .any(|s| s.attributes.get("http.route").map(String::as_str)
                == Some("/v1/docs/save/callback")),
        "{spans:#?}"
    );
    for span in spans {
        let all = format!("{span:?}");
        assert!(
            !all.contains(&token()) && !all.contains("code-1") && !all.contains("Orders, edited"),
            "{all}"
        );
    }
    assert_eq!(s.saves.waiting(), 0);
}

#[tokio::test]
async fn a_save_is_taken_once_by_the_browser_that_started_it() {
    let s = setup().await;
    let (status, body, binding) =
        start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "new_pr")).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let state = authorize(&s.gh, body["authorize_url"].as_str().unwrap(), "code-1");
    let query = format!("code=code-1&state={state}");
    // Another browser, with no cookie or another one, gets nothing and spends nothing.
    for other in [None, Some("not-the-binding")] {
        let (status, to) = back(&s.o.app, &query, other).await;
        assert_eq!(status, StatusCode::FOUND);
        assert_eq!(to, format!("{DASHBOARD}/?save_error=expired"));
    }
    assert_eq!(s.gh.exchanges.load(Ordering::SeqCst), 0);
    let (_, to) = back(&s.o.app, &query, binding.as_deref()).await;
    assert!(to.contains("saved=1"), "{to}");
    // Once only.
    let (_, to) = back(&s.o.app, &query, binding.as_deref()).await;
    assert_eq!(to, format!("{DASHBOARD}/?save_error=expired"));
    assert_eq!(s.gh.exchanges.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn an_update_commits_to_the_persons_own_pull_request_at_its_head() {
    let s = setup().await;
    save(&s, "tok-tri", COMMIT, "new_pr", "code-1").await;
    let head = doc1(&docs_of(&s.o.app, &s.f).await)["pr"]["head"]
        .as_str()
        .unwrap()
        .to_owned();
    // Another person's pull request, and a base that is not its head, are refused before GitHub.
    let (status, body, _) = start(&s.o.app, "tok-ops", save_body(&s.f, &head, "update_pr")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("not_your_pull_request"))
    );
    let (status, body, _) = start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "update_pr")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("conflict"))
    );
    assert_eq!(s.saves.waiting(), 0);

    s.now.fetch_add(10, Ordering::SeqCst);
    let to = save(&s, "tok-tri", &head, "update_pr", "code-2").await;
    assert!(to.contains("saved=2"), "{to}");
    let docs = docs_of(&s.o.app, &s.f).await;
    let doc = doc1(&docs);
    assert_eq!(doc["save"]["mode"], "update_pr");
    // The same pull request, a commit on top of the last head.
    assert_eq!(doc["pr"]["pr"], "https://github.com/o/r/pull/7");
    assert_eq!(s.gh.pulls.lock().unwrap().len(), 1);
    assert_eq!(
        s.gh.made_commits.lock().unwrap()[1]["parents"],
        json!([head])
    );
    assert_ne!(doc["pr"]["head"], json!(head));
}

#[tokio::test]
async fn a_merged_or_closed_pull_request_takes_no_update_and_the_next_save_opens_its_own() {
    let s = setup().await;
    save(&s, "tok-tri", COMMIT, "new_pr", "code-1").await;
    let head = doc1(&docs_of(&s.o.app, &s.f).await)["pr"]["head"]
        .as_str()
        .unwrap()
        .to_owned();
    let raise = json!({"kind": "format_raised", "to": kbl_core::work::FORMAT_V42});
    let (status, body) = super::features::post(&s.o.app, "tok-ops", &raise).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    // Ingest reads the pull request closed; the page shows it.
    let read = json!({"record": {"kind": "doc_pr_read", "item": s.f, "a": 1, "pr": "https://github.com/o/r/pull/7", "phase": "closed"}});
    let (status, body) = call(&s.o.app, "/v1/ingest/records", Some("tok-i1"), read).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    s.gh.pulls.lock().unwrap()[0]["state"] = json!("closed");
    assert_eq!(
        doc1(&docs_of(&s.o.app, &s.f).await)["pr"]["phase"],
        "closed"
    );
    let (status, body, _) = start(&s.o.app, "tok-tri", save_body(&s.f, &head, "update_pr")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("pull_request_closed"))
    );
    // The closed one's branch is still there, so a new one gets its own.
    s.now.fetch_add(10, Ordering::SeqCst);
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-2").await;
    assert!(to.contains("saved=2"), "{to}");
    let pulls = s.gh.pulls.lock().unwrap().clone();
    assert_eq!(pulls.len(), 2);
    assert_eq!(
        pulls[1]["head"],
        format!("kbl/{}/1-api-a-yaml-{}", s.f, &COMMIT[..7])
    );
    let doc = doc1(&docs_of(&s.o.app, &s.f).await).clone();
    assert_eq!(doc["pr"]["pr"], "https://github.com/o/r/pull/8");
    assert_eq!(doc["pr"]["phase"], Value::Null);
    // An update goes to that pull request's own branch, read from GitHub.
    s.now.fetch_add(10, Ordering::SeqCst);
    let head = doc["pr"]["head"].as_str().unwrap().to_owned();
    let to = save(&s, "tok-tri", &head, "update_pr", "code-3").await;
    assert!(to.contains("saved=3"), "{to}");
    let branch = format!("heads/kbl/{}/1-api-a-yaml-{}", s.f, &COMMIT[..7]);
    let now = doc1(&docs_of(&s.o.app, &s.f).await)["pr"]["head"].clone();
    assert_eq!(s.gh.refs.lock().unwrap()[&branch], now.as_str().unwrap());
}

#[tokio::test]
async fn a_branch_already_there_or_moved_is_a_conflict() {
    let s = setup().await;
    let branch = format!("heads/kbl/{}/1-api-a-yaml", s.f);
    s.gh.refs
        .lock()
        .unwrap()
        .insert(branch.clone(), "9".repeat(40));
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-1").await;
    assert!(to.ends_with("save_error=conflict#docs"), "{to}");
    let docs = docs_of(&s.o.app, &s.f).await;
    let save_of = &doc1(&docs)["save"];
    assert_eq!(
        (save_of["state"].as_str(), save_of["code"].as_str()),
        (Some("failed"), Some("conflict"))
    );
    assert!(
        save_of["why"]
            .as_str()
            .unwrap()
            .contains("is there already"),
        "{save_of}"
    );
    assert_eq!(doc1(&docs)["pr"], Value::Null);

    // Saved, then someone pushes to the branch: the update is a conflict and nothing moves.
    s.gh.refs.lock().unwrap().remove(&branch);
    s.now.fetch_add(10, Ordering::SeqCst);
    save(&s, "tok-tri", COMMIT, "new_pr", "code-2").await;
    let head = doc1(&docs_of(&s.o.app, &s.f).await)["pr"]["head"]
        .as_str()
        .unwrap()
        .to_owned();
    s.gh.refs
        .lock()
        .unwrap()
        .insert(branch.clone(), "8".repeat(40));
    s.now.fetch_add(10, Ordering::SeqCst);
    let to = save(&s, "tok-tri", &head, "update_pr", "code-3").await;
    assert!(to.contains("save_error=conflict"), "{to}");
    let docs = docs_of(&s.o.app, &s.f).await;
    assert!(
        doc1(&docs)["save"]["why"]
            .as_str()
            .unwrap()
            .contains("moved")
    );
    assert_eq!(
        doc1(&docs)["pr"]["head"],
        json!(head),
        "a conflict keeps the last pull request"
    );
    assert_eq!(s.gh.refs.lock().unwrap()[&branch], "8".repeat(40));
}

#[tokio::test]
async fn a_refused_exchange_or_a_cancel_writes_nothing() {
    let s = setup().await;
    s.gh.refuse_exchange.store(true, Ordering::SeqCst);
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-1").await;
    assert!(to.contains("save_error=refused"), "{to}");
    // The person said no at GitHub.
    s.now.fetch_add(10, Ordering::SeqCst);
    let (_, body, binding) = start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "new_pr")).await;
    let state = authorize(&s.gh, body["authorize_url"].as_str().unwrap(), "unused");
    let (_, to) = back(
        &s.o.app,
        &format!("error=access_denied&state={state}"),
        binding.as_deref(),
    )
    .await;
    assert!(to.contains("save_error=refused"), "{to}");
    assert!(!logged(&s.o).iter().any(|p| p.contains("doc_save")));
    assert_eq!(doc1(&docs_of(&s.o.app, &s.f).await)["save"], Value::Null);
    // Without push access the save fails as no grant, once the request is on the log.
    s.gh.refuse_exchange.store(false, Ordering::SeqCst);
    s.gh.no_push.store(true, Ordering::SeqCst);
    s.now.fetch_add(10, Ordering::SeqCst);
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-2").await;
    assert!(to.contains("save_error=no_grant"), "{to}");
    assert!(s.gh.blobs.lock().unwrap().is_empty());
}

#[tokio::test]
async fn below_triager_or_with_saving_off_is_refused_before_anything_is_kept() {
    let s = setup().await;
    for token in ["tok-viw", "tok-rae", "tok-lee"] {
        let (status, body, binding) =
            start(&s.o.app, token, save_body(&s.f, COMMIT, "new_pr")).await;
        assert_eq!(
            (status, why(&body)),
            (StatusCode::FORBIDDEN, Some("triager_required")),
            "{token}"
        );
        assert_eq!(binding, None);
        let viewer = &docs_of_as(&s.o.app, &s.f, token).await["viewer"];
        assert_eq!(viewer["save_off"], "triager_required");
    }
    let big = json!({"feature": s.f, "doc": 1, "base": COMMIT, "text": "x".repeat(256 * 1024 + 1), "mode": "new_pr"});
    let bad_base = json!({"feature": s.f, "doc": 1, "base": "main", "text": "x", "mode": "new_pr"});
    for body in [big, bad_base] {
        let (status, _, _) = start(&s.o.app, "tok-tri", body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }
    let other_doc =
        json!({"feature": s.f, "doc": 9, "base": COMMIT, "text": "x", "mode": "new_pr"});
    let (status, body, _) = start(&s.o.app, "tok-tri", other_doc).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("unknown_doc"))
    );
    // No pull request yet to update.
    let (status, body, _) = start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "update_pr")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::CONFLICT, Some("no_pull_request"))
    );
    assert_eq!(s.saves.waiting(), 0);

    // A tracker with no save file.
    let (o, f, _, _) = app_at_31().await;
    let (status, _) = call(
        &o.app,
        "/v1/work/features/docs/link",
        Some("tok-ann"),
        link_body(&f, "api/a.yaml"),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, body, _) = start(&o.app, "tok-tri", save_body(&f, COMMIT, "new_pr")).await;
    assert_eq!(
        (status, why(&body)),
        (StatusCode::NOT_FOUND, Some("save_off"))
    );
    let viewer = &docs_of(&o.app, &f).await["viewer"];
    assert_eq!(
        (viewer["save"].as_bool(), viewer["save_off"].as_str()),
        (Some(false), Some("not_configured"))
    );
    let (status, _) = back(&o.app, "code=c&state=s", Some("b")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

async fn docs_of_as(app: &Router, f: &str, token: &str) -> Value {
    let (status, body) = call(
        app,
        "/v1/work/features/docs/get",
        Some(token),
        json!({ "feature": f }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    body
}

#[tokio::test]
async fn saves_are_limited_per_doc_and_per_hour() {
    let s = setup().await;
    let body = || save_body(&s.f, COMMIT, "new_pr");
    let (status, _, _) = start(&s.o.app, "tok-tri", body()).await;
    assert_eq!(status, StatusCode::OK);
    let (status, reply, _) = start(&s.o.app, "tok-tri", body()).await;
    assert_eq!(
        (status, why(&reply)),
        (StatusCode::TOO_MANY_REQUESTS, Some("rate_limited"))
    );
    // Another person is not held back by tri's saves.
    let (status, _, _) = start(&s.o.app, "tok-ops", body()).await;
    assert_eq!(status, StatusCode::OK);
    for _ in 1..crate::saves::PER_HOUR {
        s.now
            .fetch_add(crate::saves::DOC_EVERY_SECS, Ordering::SeqCst);
        let (status, reply, _) = start(&s.o.app, "tok-tri", body()).await;
        assert_eq!(status, StatusCode::OK, "{reply}");
    }
    s.now
        .fetch_add(crate::saves::DOC_EVERY_SECS, Ordering::SeqCst);
    let (status, _, _) = start(&s.o.app, "tok-tri", body()).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    // A person keeps a few saves waiting, not thirty texts.
    assert!(s.saves.waiting() <= crate::saves::MAX_PENDING_PER_PERSON + 1);
    s.now.fetch_add(3600, Ordering::SeqCst);
    let (status, _, _) = start(&s.o.app, "tok-tri", body()).await;
    assert_eq!(status, StatusCode::OK);
}

#[tokio::test]
async fn a_save_lost_to_a_restart_or_left_at_github_ends_as_expired() {
    let s = setup().await;
    // Left at GitHub for more than ten minutes: the text is gone.
    let (_, body, binding) = start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "new_pr")).await;
    let state = authorize(&s.gh, body["authorize_url"].as_str().unwrap(), "code-1");
    s.now
        .fetch_add(crate::saves::PENDING_SECS + 1, Ordering::SeqCst);
    assert_eq!(s.saves.waiting(), 0);
    let (_, to) = back(
        &s.o.app,
        &format!("code=code-1&state={state}"),
        binding.as_deref(),
    )
    .await;
    assert_eq!(to, format!("{DASHBOARD}/?save_error=expired"));

    // A restart forgets a waiting save.
    let (_, body, binding) = start(&s.o.app, "tok-tri", save_body(&s.f, COMMIT, "new_pr")).await;
    let state = authorize(&s.gh, body["authorize_url"].as_str().unwrap(), "code-2");
    s.saves.forget();
    let (_, to) = back(
        &s.o.app,
        &format!("code=code-2&state={state}"),
        binding.as_deref(),
    )
    .await;
    assert_eq!(to, format!("{DASHBOARD}/?save_error=expired"));
    assert!(!logged(&s.o).iter().any(|p| p.contains("doc_save")));

    // A request on the log that no tracker runs, as a restart mid-save leaves it,
    // ends as expired at the next read, written by the tracker.
    let lost = json!({"kind": "doc_save_requested", "item": s.f, "request": 1, "a": 1, "base": COMMIT, "digest": DIGEST, "mode": "new_pr"});
    let (status, body) = super::features::post(&s.o.app, "tok-ops", &lost).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let docs = docs_of(&s.o.app, &s.f).await;
    let save_of = &doc1(&docs)["save"];
    assert_eq!(
        (save_of["state"].as_str(), save_of["code"].as_str()),
        (Some("failed"), Some("expired")),
        "{save_of}"
    );
    // The next save of the doc takes the next number.
    s.now.fetch_add(10, Ordering::SeqCst);
    let to = save(&s, "tok-tri", COMMIT, "new_pr", "code-3").await;
    assert!(to.contains("saved=2"), "{to}");
}

fn app_body(f: &str) -> Value {
    let mut body = save_body(f, COMMIT, "new_pr");
    body["app"] = json!(true);
    body
}

/// Opening an app's start link: the status, where it sends the browser and
/// the binding cookie it sets.
async fn open_link(app: &Router, start_url: &str) -> (StatusCode, String, Option<String>) {
    let path = start_url.strip_prefix(DASHBOARD).unwrap();
    let res = app
        .clone()
        .oneshot(Request::get(path).body(Body::empty()).unwrap())
        .await
        .unwrap();
    let to = res
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .unwrap_or_default()
        .to_owned();
    let cookie = res
        .headers()
        .get("set-cookie")
        .and_then(|v| v.to_str().ok())
        .map(str::to_owned);
    if let Some(c) = &cookie {
        assert!(c.contains("HttpOnly") && c.contains("SameSite=Lax"), "{c}");
        assert!(c.contains("Path=/v1/docs/save/callback"), "{c}");
    }
    let binding = cookie.and_then(|c| {
        c.split(';')
            .next()
            .and_then(|kv| kv.strip_prefix("kbl_save="))
            .map(str::to_owned)
    });
    (res.status(), to, binding)
}

/// GitHub sending the browser back to an app's save: the page's status and text.
async fn back_to_page(app: &Router, query: &str, binding: &str) -> (StatusCode, String) {
    let req = Request::get(format!("/v1/docs/save/callback?{query}"))
        .header("cookie", format!("kbl_save={binding}"));
    let res = app
        .clone()
        .oneshot(req.body(Body::empty()).unwrap())
        .await
        .unwrap();
    let status = res.status();
    assert!(res.headers().get("location").is_none());
    assert_eq!(
        res.headers()["content-security-policy"],
        "default-src 'none'"
    );
    let bytes = axum::body::to_bytes(res.into_body(), 1 << 20)
        .await
        .unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

/// An app's save by tri: ask, open the link, authorize, come back.
async fn app_save(s: &Setup, code: &str) -> (StatusCode, String) {
    let (status, body, binding) = start(&s.o.app, "tok-tri", app_body(&s.f)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(binding.is_none(), "an app's save sets no cookie on the app");
    let (status, to, binding) = open_link(&s.o.app, body["start_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::FOUND);
    let state = authorize(&s.gh, &to, code);
    back_to_page(
        &s.o.app,
        &format!("code={code}&state={state}"),
        &binding.unwrap(),
    )
    .await
}

fn tri_at(email: &str, verified: bool) -> Value {
    json!([
        {"email": "old@example.com", "primary": false, "verified": true},
        {"email": email, "primary": true, "verified": verified},
    ])
}

#[tokio::test]
async fn an_app_save_starts_from_a_one_time_link_and_ends_on_a_page() {
    let s = setup().await;
    *s.gh.emails.lock().unwrap() = tri_at("Tri@Example.com", true);
    let (status, body, binding) = start(&s.o.app, "tok-tri", app_body(&s.f)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert!(binding.is_none());
    assert!(body.get("authorize_url").is_none());
    let digest = kbl_core::artifact::ArtifactId::of(TEXT.as_bytes());
    assert_eq!(body["digest"], digest.as_str());
    let link = body["start_url"].as_str().unwrap().to_owned();
    assert!(
        link.starts_with(&format!("{DASHBOARD}/v1/docs/save/start?ticket=")),
        "{link}"
    );

    let (status, to, binding) = open_link(&s.o.app, &link).await;
    assert_eq!(status, StatusCode::FOUND);
    let binding = binding.unwrap();
    // Once only.
    let (status, again, none) = open_link(&s.o.app, &link).await;
    assert_eq!(status, StatusCode::GONE);
    assert!(again.is_empty() && none.is_none());

    let state = authorize(&s.gh, &to, "code-1");
    let (status, page) =
        back_to_page(&s.o.app, &format!("code=code-1&state={state}"), &binding).await;
    assert_eq!(status, StatusCode::OK);
    assert!(page.contains("request 1"), "{page}");
    let log = logged(&s.o);
    assert!(
        log.iter()
            .any(|p| p.contains("doc_save_requested") && p.contains(digest.as_str()))
    );
    assert!(log.iter().any(|p| p.contains("doc_saved")));
    assert_eq!(s.gh.pulls.lock().unwrap().len(), 1);
}

#[tokio::test]
async fn an_app_save_authorized_by_another_github_account_fails_on_the_log() {
    let s = setup().await;
    for (n, emails) in [
        tri_at("someone@example.com", true),
        tri_at("tri@example.com", false),
        Value::Null,
    ]
    .into_iter()
    .enumerate()
    {
        *s.gh.emails.lock().unwrap() = emails;
        s.now.fetch_add(10, Ordering::SeqCst);
        let (status, page) = app_save(&s, &format!("code-{n}")).await;
        assert_eq!(status, StatusCode::OK);
        assert!(page.contains("no_access"), "{page}");
    }
    let failed = logged(&s.o)
        .into_iter()
        .filter(|p| p.contains("doc_save_failed") && p.contains("no_access"))
        .count();
    assert_eq!(failed, 3);
    assert!(s.gh.blobs.lock().unwrap().is_empty());
    assert!(s.gh.pulls.lock().unwrap().is_empty());
}

#[tokio::test]
async fn a_start_link_works_for_two_minutes() {
    let s = setup().await;
    let (_, body, _) = start(&s.o.app, "tok-tri", app_body(&s.f)).await;
    s.now.fetch_add(120, Ordering::SeqCst);
    let (status, _, binding) = open_link(&s.o.app, body["start_url"].as_str().unwrap()).await;
    assert_eq!(status, StatusCode::GONE);
    assert!(binding.is_none());
}
