//! GitHub as a save talks to it: the App's user flow to get the person's
//! token, then the git data and pull request APIs as that person. Every call
//! is the tracker's, server side; the browser only follows redirects. Nothing
//! here logs a token, a code or the doc's text.

use std::time::Duration;

use base64::Engine as _;
use kbl_core::work::{SaveCode, SaveMode};
use reqwest::{Method, StatusCode, Url};
use serde_json::{Value, json};

use super::settings::SaveSettings;
use crate::tracker::saves::SaveTarget;

/// The largest answer read from GitHub.
const MAX_BODY: usize = 256 * 1024;

/// Why a save failed: the code the log carries and a short reason a person
/// reads. Never a token, a code or the text.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Failure {
    pub(crate) code: SaveCode,
    pub(crate) why: String,
}

fn fail(code: SaveCode, why: impl Into<String>) -> Failure {
    Failure {
        code,
        why: why.into(),
    }
}

/// One save, as the tracker writes it to GitHub.
pub(crate) struct Job<'a> {
    pub(crate) target: &'a SaveTarget,
    pub(crate) mode: SaveMode,
    pub(crate) base: &'a str,
    pub(crate) text: &'a str,
    pub(crate) title: String,
    pub(crate) message: String,
    pub(crate) body: String,
}

pub(crate) struct GitHub {
    http: reqwest::Client,
    client_id: String,
    client_secret: String,
    web_url: String,
    api_url: String,
}

impl GitHub {
    pub(crate) fn new(s: &SaveSettings) -> Self {
        let http = reqwest::Client::builder()
            .timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .user_agent(concat!("kbl-tracker/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("an HTTP client");
        Self {
            http,
            client_id: s.client_id.clone(),
            client_secret: s.client_secret.clone(),
            web_url: s.web_url.clone(),
            api_url: s.api_url.clone(),
        }
    }

    /// Where the browser is sent to authorize the App for the person. A
    /// GitHub App's user token has no scopes: it can do what both the App's
    /// installation and the person may.
    pub(crate) fn authorize_url(&self, redirect_uri: &str, state: &str, challenge: &str) -> String {
        let mut url = Url::parse(&format!("{}/login/oauth/authorize", self.web_url))
            .expect("web_url was checked");
        url.query_pairs_mut()
            .append_pair("client_id", &self.client_id)
            .append_pair("redirect_uri", redirect_uri)
            .append_pair("state", state)
            .append_pair("code_challenge", challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("allow_signup", "false");
        url.into()
    }

    /// Trades the code for the person's user token. Any failure is `refused`:
    /// nothing was written anywhere yet.
    pub(crate) async fn exchange(
        &self,
        code: &str,
        verifier: &str,
        redirect_uri: &str,
    ) -> Result<String, Failure> {
        let refused = || {
            fail(
                SaveCode::Refused,
                "GitHub did not give a token for the save",
            )
        };
        let url = format!("{}/login/oauth/access_token", self.web_url);
        let res = self
            .http
            .post(url)
            .header("accept", "application/json")
            .form(&[
                ("client_id", self.client_id.as_str()),
                ("client_secret", self.client_secret.as_str()),
                ("code", code),
                ("redirect_uri", redirect_uri),
                ("code_verifier", verifier),
            ])
            .send()
            .await
            .map_err(|_| refused())?;
        if !res.status().is_success() {
            return Err(refused());
        }
        // GitHub refuses a code with a 200 and an `error`.
        let answer = read_json(res).await.map_err(|_| refused())?;
        answer
            .get("access_token")
            .and_then(Value::as_str)
            .filter(|t| !t.is_empty())
            .map(str::to_owned)
            .ok_or_else(refused)
    }

    /// The primary email of the account the token is for, when GitHub says
    /// it is verified. A refusal (the App lacks the email permission, say)
    /// is `no_access`: the account cannot be shown to be the person's.
    pub(crate) async fn primary_email(&self, token: &str) -> Result<String, Failure> {
        let unknown = || {
            fail(
                SaveCode::NoAccess,
                "GitHub did not show a verified email for the account that authorized the save",
            )
        };
        let res = self
            .http
            .get(format!("{}/user/emails", self.api_url))
            .bearer_auth(token)
            .header("accept", "application/vnd.github+json")
            .send()
            .await
            .map_err(|_| unknown())?;
        if !res.status().is_success() {
            return Err(unknown());
        }
        let emails = read_json(res).await.map_err(|_| unknown())?;
        emails
            .as_array()
            .and_then(|all| {
                all.iter().find(|e| {
                    e.get("primary").and_then(Value::as_bool) == Some(true)
                        && e.get("verified").and_then(Value::as_bool) == Some(true)
                })
            })
            .and_then(|e| e.get("email").and_then(Value::as_str))
            .map(str::to_owned)
            .ok_or_else(unknown)
    }

    /// Commits `job.text` to the doc's path on top of `job.base`, on the
    /// doc's branch, and opens the pull request or finds the open one.
    /// Answers the pull request's URL and the branch's new head.
    pub(crate) async fn save(
        &self,
        token: &str,
        job: &Job<'_>,
    ) -> Result<(String, String), Failure> {
        let api = Api {
            gh: self,
            token,
            repo: &job.target.repo,
        };
        let repo = api.call(Method::GET, "", None).await?;
        let can_push = repo
            .pointer("/permissions/push")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if !can_push {
            return Err(fail(
                SaveCode::NoGrant,
                "your GitHub account cannot write to this repo",
            ));
        }
        let default_branch = repo
            .get("default_branch")
            .and_then(Value::as_str)
            .ok_or_else(|| fail(SaveCode::Refused, "GitHub did not name the default branch"))?
            .to_owned();
        // An update goes to the pull request's own branch, and only while it is open.
        let branch = match job.target.pr {
            Some(n) if job.mode == SaveMode::UpdatePr => {
                let pull = api
                    .call(Method::GET, &format!("/pulls/{n}"), None)
                    .await
                    .map_err(|f| gone_is_conflict(f, "the pull request is gone"))?;
                if pull.get("state").and_then(Value::as_str) != Some("open") {
                    return Err(fail(
                        SaveCode::Conflict,
                        "the pull request was merged or closed; save again to open a new one",
                    ));
                }
                pull.pointer("/head/ref")
                    .and_then(Value::as_str)
                    .filter(|b| !b.is_empty())
                    .ok_or_else(|| fail(SaveCode::Refused, "GitHub did not name the branch"))?
                    .to_owned()
            }
            _ => job.target.branch.clone(),
        };
        let branch_ref = format!("heads/{branch}");
        if job.mode == SaveMode::UpdatePr {
            let head = api
                .call(Method::GET, &format!("/git/ref/{branch_ref}"), None)
                .await
                .map_err(|f| gone_is_conflict(f, "the pull request's branch is gone"))?;
            if head.pointer("/object/sha").and_then(Value::as_str) != Some(job.base) {
                return Err(fail(
                    SaveCode::Conflict,
                    "the pull request's branch moved since you opened the doc",
                ));
            }
        }
        let base = api
            .call(Method::GET, &format!("/git/commits/{}", job.base), None)
            .await
            .map_err(|f| {
                gone_is_conflict(f, "the commit the draft was based on is not in the repo")
            })?;
        let base_tree = sha(&base, "/tree/sha")?;
        let content = base64::engine::general_purpose::STANDARD.encode(job.text.as_bytes());
        let blob = api
            .call(
                Method::POST,
                "/git/blobs",
                Some(json!({ "content": content, "encoding": "base64" })),
            )
            .await?;
        let tree = api
            .call(
                Method::POST,
                "/git/trees",
                Some(json!({
                    "base_tree": base_tree,
                    "tree": [{ "path": job.target.path, "mode": "100644", "type": "blob", "sha": sha(&blob, "/sha")? }],
                })),
            )
            .await?;
        let commit = api
            .call(
                Method::POST,
                "/git/commits",
                Some(json!({ "message": job.message, "tree": sha(&tree, "/sha")?, "parents": [job.base] })),
            )
            .await?;
        let head = sha(&commit, "/sha")?;
        match job.mode {
            SaveMode::NewPr => {
                let made = json!({ "ref": format!("refs/{branch_ref}"), "sha": head });
                api.call(Method::POST, "/git/refs", Some(made))
                    .await
                    .map_err(|f| match f.code {
                        SaveCode::Conflict => fail(
                            SaveCode::Conflict,
                            format!(
                                "the branch {branch} is there already: another save of this doc is open"
                            ),
                        ),
                        _ => f,
                    })?;
            }
            SaveMode::UpdatePr => {
                // Not forced: a branch that moved since the check is refused.
                let moved = json!({ "sha": head, "force": false });
                api.call(
                    Method::PATCH,
                    &format!("/git/refs/{branch_ref}"),
                    Some(moved),
                )
                .await
                .map_err(|f| match f.code {
                    SaveCode::Conflict => fail(
                        SaveCode::Conflict,
                        "the pull request's branch moved since you opened the doc",
                    ),
                    _ => f,
                })?;
            }
        }
        let owner = job.target.repo.split('/').next().unwrap_or_default();
        let open = api
            .call(
                Method::GET,
                &format!("/pulls?state=open&per_page=1&head={owner}:{branch}"),
                None,
            )
            .await
            .map_err(|f| pushed(f, &branch))?;
        let found = open
            .as_array()
            .and_then(|a| a.first())
            .and_then(|p| p.get("html_url"))
            .and_then(Value::as_str)
            .map(str::to_owned);
        let pr = match found {
            Some(url) => url,
            None => {
                let pull = json!({
                    "title": job.title,
                    "head": branch.as_str(),
                    "base": default_branch,
                    "body": job.body,
                });
                let made = api
                    .call(Method::POST, "/pulls", Some(pull))
                    .await
                    .map_err(|f| pushed(f, &branch))?;
                made.get("html_url")
                    .and_then(Value::as_str)
                    .map(str::to_owned)
                    .ok_or_else(|| pushed(fail(SaveCode::Refused, ""), &branch))?
            }
        };
        if !pr.starts_with("https://") || pr.len() > kbl_core::work::MAX_SAVE_PR {
            return Err(pushed(fail(SaveCode::Refused, ""), &branch));
        }
        Ok((pr, head))
    }
}

/// A failure after the branch got the commit: the commit is there, the pull
/// request is not.
fn pushed(f: Failure, branch: &str) -> Failure {
    fail(
        f.code,
        format!("the commit is on {branch}, but the pull request was not opened"),
    )
}

/// A 404 on a thing the draft names: it moved, so the draft no longer fits.
fn gone_is_conflict(f: Failure, why: &str) -> Failure {
    match f.code {
        SaveCode::NoAccess | SaveCode::Conflict => fail(SaveCode::Conflict, why),
        _ => f,
    }
}

fn sha(v: &Value, at: &str) -> Result<String, Failure> {
    v.pointer(at)
        .and_then(Value::as_str)
        .filter(|s| s.len() == 40 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
        .map(str::to_owned)
        .ok_or_else(|| fail(SaveCode::Refused, "GitHub answered with no commit id"))
}

/// The REST API of one repo, as one person.
struct Api<'a> {
    gh: &'a GitHub,
    token: &'a str,
    repo: &'a str,
}

impl Api<'_> {
    async fn call(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<Value, Failure> {
        let url = format!("{}/repos/{}{path}", self.gh.api_url, self.repo);
        let mut req = self
            .gh
            .http
            .request(method, url)
            .bearer_auth(self.token)
            .header("accept", "application/vnd.github+json")
            .header("x-github-api-version", "2022-11-28");
        if let Some(b) = body {
            req = req.json(&b);
        }
        let res = req
            .send()
            .await
            .map_err(|_| fail(SaveCode::Refused, "GitHub could not be reached"))?;
        let status = res.status();
        if !status.is_success() {
            return Err(by_status(status));
        }
        read_json(res)
            .await
            .map_err(|()| fail(SaveCode::Refused, "GitHub's answer could not be read"))
    }
}

/// What a refusal by GitHub means for the save.
pub(crate) fn by_status(status: StatusCode) -> Failure {
    match status.as_u16() {
        401 => fail(SaveCode::NoAccess, "GitHub did not take your sign-in"),
        // GitHub answers 404 for a repo the person or the App cannot see.
        404 => fail(
            SaveCode::NoAccess,
            "your GitHub account or the KBL App cannot see this repo",
        ),
        403 => fail(
            SaveCode::NoGrant,
            "the KBL App or your GitHub account may not write to this repo",
        ),
        409 | 422 => fail(SaveCode::Conflict, "the repo changed under the save"),
        n => fail(SaveCode::Refused, format!("GitHub answered {n}")),
    }
}

async fn read_json(mut res: reqwest::Response) -> Result<Value, ()> {
    let mut body = Vec::new();
    while let Some(chunk) = res.chunk().await.map_err(|_| ())? {
        body.extend_from_slice(&chunk);
        if body.len() > MAX_BODY {
            return Err(());
        }
    }
    serde_json::from_slice(&body).map_err(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_maps_to_a_save_code() {
        let code = |n: u16| by_status(StatusCode::from_u16(n).unwrap()).code;
        assert_eq!(code(401), SaveCode::NoAccess);
        assert_eq!(code(404), SaveCode::NoAccess);
        assert_eq!(code(403), SaveCode::NoGrant);
        assert_eq!(code(409), SaveCode::Conflict);
        assert_eq!(code(422), SaveCode::Conflict);
        assert_eq!(code(500), SaveCode::Refused);
    }
}
