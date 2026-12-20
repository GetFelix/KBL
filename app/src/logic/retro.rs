//! A retro as a person decides it (format 40): the repo whose failures opened it, what its
//! signals said, and the one change its holder proposed. Review comments that opened a retro
//! (format 63) show as quotes under their concern, each with a link to where it was said when
//! the request is on GitHub. Accepting or rejecting the proposal is the person's call.

use serde::Deserialize;
use serde_json::{Value, json};

use super::card::parse_pr;
use super::features::Request;

/// A retro as the item list has it, from the fold.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct RetroRow {
    pub repo: String,
    pub count: u32,
    pub threshold: u32,
    pub signals: u32,
    pub group: Option<String>,
    pub proposal: Option<Value>,
    pub decided: Option<bool>,
}

impl RetroRow {
    /// Whether a person can accept or reject the proposal now: one stands, no one has
    /// decided, and no agent holds the retro.
    pub fn open_proposal(&self, held: bool) -> bool {
        self.proposal.is_some() && self.decided.is_none() && !held
    }
}

/// One comment as the tracker logged it, with where it was said.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Quote {
    pub id: String,
    /// `file:line`, the file alone, or none for a review's own words.
    pub place: Option<String>,
    pub body: String,
    pub link: Option<String>,
}

/// What one signal record said: a text, or the review comments it carried.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Said {
    pub text: Option<String>,
    pub quotes: Vec<Quote>,
}

/// The retro's read: what its signals said, oldest first.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RetroRead {
    pub said: Vec<Said>,
    /// Records retention trimmed, which say nothing now.
    pub gone: usize,
    pub why: Option<String>,
}

/// Reads `GET /v1/work/items/{item}/retro`. `source` is the retro's, which decides whether a
/// comment gets a link.
pub fn parse_read(body: &Value, source: Option<&str>) -> RetroRead {
    let mut read = RetroRead {
        why: body["retro"]["proposal"]["why"].as_str().map(str::to_owned),
        ..RetroRead::default()
    };
    for s in body["said"].as_array().into_iter().flatten() {
        let pr = s["pr"].as_str();
        let quotes: Vec<Quote> = s["comments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|c| {
                let id = c["id"].as_str()?.to_owned();
                let path = c["path"].as_str();
                let place = match (path, c["line"].as_u64()) {
                    (Some(p), Some(l)) => Some(format!("{p}:{l}")),
                    (Some(p), None) => Some(p.to_owned()),
                    (None, _) => None,
                };
                Some(Quote {
                    link: pr.and_then(|pr| comment_link(source, pr, &id)),
                    id,
                    place,
                    body: c["body"].as_str().unwrap_or_default().to_owned(),
                })
            })
            .collect();
        let text = s["text"].as_str().map(str::to_owned);
        if text.is_none() && quotes.is_empty() {
            read.gone += 1;
            continue;
        }
        read.said.push(Said {
            // A comment record's text repeats its quotes.
            text: text.filter(|_| quotes.is_empty()),
            quotes,
        });
    }
    read
}

/// Where a comment was said: on GitHub, an inline comment's thread or a review. None for any
/// other source or a request recorded in another shape.
pub fn comment_link(source: Option<&str>, pr: &str, id: &str) -> Option<String> {
    if source != Some("github") {
        return None;
    }
    let url = parse_pr(pr)
        .1
        .filter(|u| u.starts_with("https://github.com/"))?;
    let digits = |s: &str| (!s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())).then_some(());
    if let Some(n) = id.strip_prefix("comment-") {
        digits(n)?;
        return Some(format!("{url}#discussion_r{n}"));
    }
    if let Some(n) = id.strip_prefix("review-") {
        digits(n)?;
        return Some(format!("{url}#pullrequestreview-{n}"));
    }
    None
}

/// A review comments group in words: the review check it falls under, or its directory.
pub fn group_text(group: &str) -> String {
    if let Some(check) = group.strip_prefix("check:") {
        return format!("the review check {check}");
    }
    match group.strip_prefix("path:") {
        Some(".") => "files at the top of the repo".into(),
        Some("-") => "the request as a whole".into(),
        Some(dir) => dir.to_owned(),
        None => group.to_owned(),
    }
}

/// What opened the retro, in one line.
pub fn summary(r: &RetroRow) -> String {
    let n = r.count;
    match &r.group {
        Some(g) => format!(
            "{n} review comment{} on {} in {}, against a threshold of {}.",
            if n == 1 { "" } else { "s" },
            group_text(g),
            r.repo,
            r.threshold
        ),
        None => format!(
            "{n} failure signal{} in {}, against a threshold of {}.",
            if n == 1 { "" } else { "s" },
            r.repo,
            r.threshold
        ),
    }
}

/// The proposed change as the page lists it: a heading, short facts, and its text.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub heading: String,
    pub facts: Vec<(String, String)>,
    pub text: Option<String>,
}

/// Reads a `RetroChange` as the fold serializes it.
pub fn change(v: &Value) -> Option<Change> {
    let s = |k: &str| v[k].as_str().map(str::to_owned);
    Some(match v["kind"].as_str()? {
        "rules" => Change {
            heading: "New rules text for the repo".into(),
            facts: Vec::new(),
            text: s("text"),
        },
        "check" => {
            let mut facts = vec![("Command".into(), s("command")?)];
            if let Some(ci) = s("ci") {
                facts.push(("CI check".into(), ci));
            }
            Change {
                heading: "A new rules check".into(),
                facts,
                text: None,
            }
        }
        "procedure" => Change {
            heading: format!("An edit to the procedure {}", s("procedure")?),
            facts: Vec::new(),
            text: s("text"),
        },
        "review_check" => {
            let paths: Vec<&str> = v["paths"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            let mut facts = vec![
                ("Name".into(), s("name")?),
                ("Files".into(), paths.join(", ")),
            ];
            facts.push((
                "Tier".into(),
                s("tier").unwrap_or_else(|| "the final review's".into()),
            ));
            Change {
                heading: "A new review check".into(),
                facts,
                text: s("text"),
            }
        }
        _ => return None,
    })
}

/// What accepting the change does, in one line.
pub fn accept_effect(v: &Value) -> &'static str {
    match v["kind"].as_str() {
        Some("rules") => "Accepting makes this the repo's rules text for every claim after it.",
        Some("check") => "Accepting adds the check to the repo's rules for every claim after it.",
        Some("procedure") => {
            "Accepting records the edit; you make it in the procedures the repo's pools load."
        }
        Some("review_check") => {
            "Accepting adds the check to the repo's review checks: a request whose files match gets a check review."
        }
        _ => "Accepting records the change.",
    }
}

/// The person's accept of the retro's proposal.
pub fn accept_request(item: &str) -> Request {
    Request {
        path: "/v1/work/retro/accept".into(),
        body: json!({ "item": item }),
    }
}

/// The person's reject of the retro's proposal, which closes the retro. An empty reason is
/// left out.
pub fn reject_request(item: &str, reason: &str) -> Request {
    let mut body = json!({ "item": item });
    let reason = reason.trim();
    if !reason.is_empty() {
        body["reason"] = json!(reason);
    }
    Request {
        path: "/v1/work/retro/reject".into(),
        body,
    }
}

/// A refusal of an accept in words.
pub fn refusal(why: &str) -> Option<&'static str> {
    Some(match why {
        "not_ready" => "An agent still holds the retro. Decide once it finishes.",
        "stale_proposal" => {
            "The repo's rules or review checks moved since this was proposed, so it no longer applies. Reject it, and the next retro starts from what holds now."
        }
        "limit_reached" => "The repo already has as many review checks as it can hold.",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_comment_links_to_its_thread_or_review_only_on_github() {
        assert_eq!(
            comment_link(Some("github"), "GetFelix/felix#12", "comment-345").as_deref(),
            Some("https://github.com/GetFelix/felix/pull/12#discussion_r345")
        );
        assert_eq!(
            comment_link(Some("github"), "GetFelix/felix#12", "review-9").as_deref(),
            Some("https://github.com/GetFelix/felix/pull/12#pullrequestreview-9")
        );
        assert_eq!(comment_link(Some("gitlab"), "g/p#12", "comment-345"), None);
        assert_eq!(
            comment_link(Some("github"), "GetFelix/felix#12", "comment-x"),
            None
        );
        assert_eq!(
            comment_link(Some("github"), "GetFelix/felix#12", "note-1"),
            None
        );
        assert_eq!(comment_link(Some("github"), "not a ref", "comment-1"), None);
    }

    #[test]
    fn the_read_quotes_comments_keeps_other_texts_and_counts_what_is_gone() {
        let body = json!({
            "retro": { "proposal": { "why": "Same client, five times." } },
            "said": [
                { "at": 3, "text": "Attempt 1 gave up: clippy" },
                { "at": 7, "text": "Review comments on GetFelix/felix#12: ...", "pr": "GetFelix/felix#12",
                  "comments": [
                    { "id": "comment-1", "path": "src/db/pool.rs", "line": 4, "body": "Use the shared client.", "at_ms": 1 },
                    { "id": "review-2", "body": "Split this.", "at_ms": 2 }
                  ] },
                { "at": 9 }
            ]
        });
        let r = parse_read(&body, Some("github"));
        assert_eq!(r.why.as_deref(), Some("Same client, five times."));
        assert_eq!(r.gone, 1);
        assert_eq!(r.said.len(), 2);
        assert_eq!(r.said[0].text.as_deref(), Some("Attempt 1 gave up: clippy"));
        assert_eq!(r.said[1].text, None);
        let q = &r.said[1].quotes;
        assert_eq!(q[0].place.as_deref(), Some("src/db/pool.rs:4"));
        assert_eq!(
            q[0].link.as_deref(),
            Some("https://github.com/GetFelix/felix/pull/12#discussion_r1")
        );
        assert_eq!(q[1].place, None);
    }

    #[test]
    fn groups_and_the_summary_read_as_words() {
        assert_eq!(group_text("check:db-client"), "the review check db-client");
        assert_eq!(group_text("path:src/db"), "src/db");
        assert_eq!(group_text("path:."), "files at the top of the repo");
        assert_eq!(group_text("path:-"), "the request as a whole");
        let r = RetroRow {
            repo: "GetFelix/felix".into(),
            count: 5,
            threshold: 5,
            group: Some("path:src/db".into()),
            ..RetroRow::default()
        };
        assert_eq!(
            summary(&r),
            "5 review comments on src/db in GetFelix/felix, against a threshold of 5."
        );
        let r = RetroRow {
            group: None,
            count: 1,
            ..r
        };
        assert_eq!(
            summary(&r),
            "1 failure signal in GetFelix/felix, against a threshold of 5."
        );
    }

    #[test]
    fn each_kind_of_change_lists_what_it_would_do() {
        let c = change(&json!({
            "kind": "review_check", "name": "db-client", "paths": ["src/db/**"], "text": "Use the shared client."
        }))
        .unwrap();
        assert_eq!(c.heading, "A new review check");
        assert_eq!(
            c.facts,
            [
                ("Name".to_owned(), "db-client".to_owned()),
                ("Files".to_owned(), "src/db/**".to_owned()),
                ("Tier".to_owned(), "the final review's".to_owned()),
            ]
        );
        assert_eq!(c.text.as_deref(), Some("Use the shared client."));
        let c =
            change(&json!({ "kind": "check", "command": "cargo clippy", "ci": "lint" })).unwrap();
        assert_eq!(c.facts.len(), 2);
        assert!(change(&json!({ "kind": "something new" })).is_none());
        assert!(accept_effect(&json!({ "kind": "review_check" })).contains("review checks"));
    }

    #[test]
    fn a_proposal_is_open_until_decided_and_while_no_agent_holds_it() {
        let mut r = RetroRow {
            proposal: Some(json!({ "kind": "rules", "text": "x" })),
            ..RetroRow::default()
        };
        assert!(r.open_proposal(false));
        assert!(!r.open_proposal(true));
        r.decided = Some(true);
        assert!(!r.open_proposal(false));
        assert!(!RetroRow::default().open_proposal(false));
    }

    #[test]
    fn a_reject_leaves_out_an_empty_reason() {
        assert_eq!(reject_request("w1", "  ").body, json!({ "item": "w1" }));
        assert_eq!(
            reject_request("w1", " Too broad ").body,
            json!({ "item": "w1", "reason": "Too broad" })
        );
        assert_eq!(accept_request("w1").path, "/v1/work/retro/accept");
    }
}
