//! Saving a doc as a pull request (docs/design/spec-editor.md#saving-as-a-pull-request):
//! what the tracker checks against the fold before a person is sent to GitHub,
//! the request it writes as the person once GitHub has given their token, and
//! the outcome it writes as itself. The text and the token are never here:
//! the log carries the text's digest, the commit it was based on and the
//! pull request it ended in.

use kbl_core::org::Role;
use kbl_core::work::{SaveCode, SaveMode};
use kbl_core::work_fold::{Feature, SaveState};

use super::*;

/// Where a save goes on GitHub, as the fold has the doc.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SaveTarget {
    /// `owner/name`.
    pub(crate) repo: String,
    pub(crate) path: String,
    /// The branch a new pull request is made from: `kbl/<feature>/<doc>-<slug>`
    /// for the doc's first, and with the base commit's first seven digits after
    /// it once an earlier one was merged or closed, whose branch may still be there.
    pub(crate) branch: String,
    /// The number of the pull request an update adds to. Its branch is read
    /// from GitHub, since it may be either name.
    pub(crate) pr: Option<u64>,
}

/// The number of a pull request from its link, `https://.../pull/<n>`.
fn pr_number(url: &str) -> Option<u64> {
    let (_, n) = url.rsplit_once("/pull/")?;
    n.parse().ok().filter(|n| *n > 0)
}

/// A save as the person asked for it.
pub(crate) struct SaveAsk<'a> {
    pub(crate) person: &'a Key,
    pub(crate) role: Role,
    pub(crate) feature: &'a ItemId,
    pub(crate) doc: u32,
    pub(crate) base: &'a str,
    pub(crate) mode: SaveMode,
}

/// The longest slug of a doc's path in its branch name.
const MAX_SLUG: usize = 48;

/// The doc's path as a branch name part: lowercase letters and digits with
/// single dashes between them.
pub(crate) fn slug(path: &str) -> String {
    let mut out = String::new();
    for c in path.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
        if out.len() >= MAX_SLUG {
            break;
        }
    }
    let out = out.trim_end_matches('-');
    if out.is_empty() {
        "doc".into()
    } else {
        out.to_owned()
    }
}

/// `owner/name` with each part of letters, digits, `.`, `-` and `_` only, so
/// it goes into a GitHub API path as it is.
fn github_repo(repo: &str) -> bool {
    let part = |p: &str| {
        !p.is_empty()
            && p != "."
            && p != ".."
            && p.len() <= 100
            && p.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))
    };
    repo.split_once('/')
        .is_some_and(|(owner, name)| part(owner) && part(name))
}

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
}

/// Whether `ask` may be saved as the fold has the feature now. Refuses
/// below triager, on a closed feature, outside a GitHub repo, and an update
/// that is not to the person's own pull request at its head.
fn check(state: &State, f: &Feature, ask: &SaveAsk<'_>) -> Result<SaveTarget, Error> {
    if ask.role < Role::Triager {
        return Err(Error::Forbidden {
            why: "triager_required".into(),
        });
    }
    if f.closed.is_some() {
        return Err(refused("feature_closed"));
    }
    let on_github = state
        .items
        .get(ask.feature)
        .and_then(|i| i.target.as_ref())
        .is_some_and(|t| t.source == "github");
    let doc = f
        .docs
        .docs
        .get(&ask.doc)
        .ok_or_else(|| refused("unknown_doc"))?;
    if !on_github || !github_repo(&doc.repo) {
        return Err(refused("not_github"));
    }
    let mut pr_to_update = None;
    if ask.mode == SaveMode::UpdatePr {
        let pr = doc.pr.as_ref().ok_or_else(|| refused("no_pull_request"))?;
        // Another person's pull request is theirs to change; the draft would
        // drop what they committed after it.
        if pr.by != *ask.person {
            return Err(refused("not_your_pull_request"));
        }
        // A merged or closed pull request takes no more commits.
        if !pr.open() {
            return Err(refused("pull_request_closed"));
        }
        if pr.head != ask.base {
            return Err(refused("conflict"));
        }
        pr_to_update = Some(pr_number(&pr.pr).ok_or_else(|| refused("no_pull_request"))?);
    }
    let mut branch = format!("kbl/{}/{}-{}", ask.feature, ask.doc, slug(&doc.path));
    if ask.mode == SaveMode::NewPr && doc.pr.is_some() {
        let short: String = ask.base.chars().take(7).collect();
        branch = format!("{branch}-{short}");
    }
    Ok(SaveTarget {
        repo: doc.repo.clone(),
        path: doc.path.clone(),
        branch,
        pr: pr_to_update,
    })
}

impl<B: Broker> Tracker<B> {
    /// Checks a save before the person is sent to GitHub. Writes nothing.
    pub(crate) async fn doc_save_check(&self, ask: &SaveAsk<'_>) -> Result<SaveTarget, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let f = core
            .state
            .features
            .get(ask.feature)
            .ok_or_else(|| refused("not_a_feature"))?;
        check(&core.state, f, ask)
    }

    /// Writes `doc_save_requested` as the person, once GitHub has given their
    /// token. The caller holds the doc's only running save in this process,
    /// so a save the fold still has pending was lost to a restart: it ends as
    /// `expired` first. Answers the request's number and where it goes.
    pub(crate) async fn doc_save_begin(
        &self,
        ask: &SaveAsk<'_>,
        digest: &str,
    ) -> Result<(u32, SaveTarget), Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let f = core
            .state
            .features
            .get(ask.feature)
            .ok_or_else(|| refused("not_a_feature"))?;
        let target = check(&core.state, f, ask)?;
        let stale = f
            .docs
            .docs
            .get(&ask.doc)
            .and_then(|d| d.save.as_ref())
            .filter(|s| s.state == SaveState::Pending)
            .map(|s| s.request);
        if let Some(request) = stale {
            self.expire(&mut core, ask.feature, request).await?;
        }
        let request = core
            .state
            .features
            .get(ask.feature)
            .map_or(1, |f| f.docs.saves_issued.saturating_add(1));
        let record = WorkRecord::DocSaveRequested {
            item: ask.feature.clone(),
            request,
            a: ask.doc,
            base: ask.base.to_owned(),
            digest: digest.to_owned(),
            mode: ask.mode,
        };
        tools::check_sizes(&record)?;
        self.append(&mut core, Actor::Person, ask.person.clone(), record)
            .await?;
        Ok((request, target))
    }

    /// Writes how save `request` of `feature` ended, as the tracker.
    pub(crate) async fn doc_save_end(
        &self,
        feature: &ItemId,
        request: u32,
        outcome: Result<(String, String), (SaveCode, String)>,
    ) -> Result<u64, Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let item = feature.clone();
        let ended = outcome.as_ref().err().map(|(code, _)| *code);
        let record = match outcome {
            Ok((pr, head)) => WorkRecord::DocSaved {
                item,
                request,
                pr,
                head,
            },
            Err((code, why)) => WorkRecord::DocSaveFailed {
                item,
                request,
                code,
                why: cut(&why, kbl_core::work::MAX_SAVE_WHY),
            },
        };
        tools::check_sizes(&record)?;
        let me = self.0.me.clone();
        let offset = self.append(&mut core, Actor::Tracker, me, record).await?;
        super::doc_metrics::count_save(&self.0.settings.team, ended);
        Ok(offset)
    }

    /// Ends as `expired` every save of `feature` the fold has pending and
    /// `running` says no request of this process holds: the tracker that
    /// held it restarted, so its text and token are gone.
    pub(crate) async fn doc_saves_sweep(
        &self,
        feature: &ItemId,
        running: &(dyn Fn(u32) -> bool + Sync),
    ) -> Result<(), Error> {
        self.begin().await?;
        let mut core = self.0.core.lock().await;
        let lost: Vec<u32> = core
            .state
            .features
            .get(feature)
            .map(|f| {
                f.docs
                    .docs
                    .iter()
                    .filter_map(|(a, d)| d.save.as_ref().map(|s| (*a, s)))
                    .filter(|(a, s)| s.state == SaveState::Pending && !running(*a))
                    .map(|(_, s)| s.request)
                    .collect()
            })
            .unwrap_or_default();
        for request in lost {
            self.expire(&mut core, feature, request).await?;
        }
        Ok(())
    }

    async fn expire(&self, core: &mut Core, feature: &ItemId, request: u32) -> Result<u64, Error> {
        let record = WorkRecord::DocSaveFailed {
            item: feature.clone(),
            request,
            code: SaveCode::Expired,
            why: "the tracker restarted before the save ended; save again".into(),
        };
        let offset = self
            .append(core, Actor::Tracker, self.0.me.clone(), record)
            .await?;
        super::doc_metrics::count_save(&self.0.settings.team, Some(SaveCode::Expired));
        Ok(offset)
    }
}

/// At most `max` bytes of `text`, cut on a character boundary, with no
/// control character but a newline.
fn cut(text: &str, max: usize) -> String {
    let mut out = String::new();
    for c in text.chars() {
        let c = if c.is_control() && c != '\n' { ' ' } else { c };
        if out.len() + c.len_utf8() > max {
            break;
        }
        out.push(c);
    }
    if out.trim().is_empty() {
        "the save failed".into()
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slug_is_short_lowercase_and_never_empty() {
        assert_eq!(slug("api/Orders API.yaml"), "api-orders-api-yaml");
        assert_eq!(slug("///"), "doc");
        assert_eq!(slug(&"a".repeat(200)).len(), MAX_SLUG);
        assert_eq!(slug("docs/spec.md"), "docs-spec-md");
    }

    #[test]
    fn only_an_owner_and_name_of_plain_parts_is_a_github_repo() {
        assert!(github_repo("GetFelix/kbl"));
        assert!(github_repo("o/r.js"));
        for bad in ["o", "o/r/x", "../r", "o/..", "o/r?x", "o /r", "/r"] {
            assert!(!github_repo(bad), "{bad}");
        }
    }

    #[test]
    fn a_reason_is_cut_to_its_bound_without_control_characters() {
        assert_eq!(cut("a\tb\nc", 100), "a b\nc");
        assert_eq!(cut(&"é".repeat(600), 1024).len(), 1024);
        assert_eq!(cut("\u{7}", 10), "the save failed");
    }
}
