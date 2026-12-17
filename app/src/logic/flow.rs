//! A feature's flowcharts as lists (docs/design/spec-editor.md#flowcharts): each bound step of a
//! linked `.mmd` file, the file and section it names, and the items that change that file with
//! their status. A port of the web page's flow.ts minus the editor's preview, which comes with
//! the editor. The steps come from the page's own fold (`feature_json`'s `flows`), so a step's
//! status moves as soon as a record lands.

use serde::{Deserialize, Deserializer};
use serde_json::Value;

use super::feature_graph::{GraphNode, GraphStatus, status_of};
use super::features::spec_href;
use super::plain::plain;

/// A step's status, from the stages of the items that change its file.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StepStatus {
    #[default]
    NoItems,
    NotStarted,
    InProgress,
    Blocked,
    Done,
}

impl StepStatus {
    /// An unknown status from a newer build reads as no items.
    pub fn from_key(s: &str) -> Self {
        match s {
            "not_started" => Self::NotStarted,
            "in_progress" => Self::InProgress,
            "blocked" => Self::Blocked,
            "done" => Self::Done,
            _ => Self::NoItems,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::NoItems => "no_items",
            Self::NotStarted => "not_started",
            Self::InProgress => "in_progress",
            Self::Blocked => "blocked",
            Self::Done => "done",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::NoItems => "No items",
            Self::NotStarted => "Not started",
            Self::InProgress => "In progress",
            Self::Blocked => "Blocked",
            Self::Done => "Done",
        }
    }

    /// A shape beside the word, so a status never rests on colour alone.
    pub fn glyph(self) -> &'static str {
        match self {
            Self::NoItems => "○",
            Self::NotStarted => "·",
            Self::InProgress => "◐",
            Self::Blocked => "■",
            Self::Done => "✓",
        }
    }
}

fn step_status<'de, D: Deserializer<'de>>(d: D) -> Result<StepStatus, D::Error> {
    let v = Value::deserialize(d)?;
    Ok(v.as_str().map(StepStatus::from_key).unwrap_or_default())
}

/// An item that changes a step's file.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct StepItem {
    pub item: String,
    pub title: String,
    pub stage: Option<String>,
    pub stale: bool,
    pub needs: Option<String>,
    pub section: Option<String>,
}

/// One bound step: the file it names, the linked doc that file is, and the items that change it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FlowStep {
    pub id: String,
    pub doc: String,
    pub section: Option<String>,
    /// The linked doc the step's file is, or None when it is not linked to the feature.
    pub a: Option<u32>,
    pub items: Vec<StepItem>,
    #[serde(deserialize_with = "step_status")]
    pub status: StepStatus,
}

/// A linked flow doc and the steps ingest read from it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
#[serde(default)]
pub struct FlowOverlay {
    pub a: u32,
    pub repo: String,
    pub path: String,
    pub title: String,
    /// The commit read at, or None before ingest has read the file.
    pub commit: Option<String>,
    /// The code of a failed read newer than the good one shown.
    pub error: Option<String>,
    pub steps: Vec<FlowStep>,
}

/// The page's flows, with every string made plain. A page from an older build has none, and a
/// row this build does not read is left out.
pub fn parse_flows(v: Option<&Value>) -> Vec<FlowOverlay> {
    let mut out: Vec<FlowOverlay> = v
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|f| serde_json::from_value(f.clone()).ok())
                .collect()
        })
        .unwrap_or_default();
    let p = |s: &mut String| *s = plain(s);
    let po = |s: &mut Option<String>| {
        if let Some(x) = s {
            *x = plain(x);
        }
    };
    for f in &mut out {
        p(&mut f.repo);
        p(&mut f.path);
        p(&mut f.title);
        po(&mut f.commit);
        po(&mut f.error);
        for s in &mut f.steps {
            p(&mut s.id);
            p(&mut s.doc);
            po(&mut s.section);
            for i in &mut s.items {
                p(&mut i.item);
                p(&mut i.title);
                po(&mut i.section);
            }
        }
    }
    out
}

/// The line every flow view shows until the drawn diagram is built.
pub const NOT_DRAWN_LINE: &str = "The drawn diagram is not built yet: KBL shows the steps as a list until the Mermaid library is added.";

/// An item's status as the dependency graph shows it: the same words and marks.
pub fn item_status(i: &StepItem) -> GraphStatus {
    status_of(&GraphNode {
        stage: i.stage.clone(),
        stale: i.stale,
        needs: i.needs.clone(),
        ..GraphNode::default()
    })
}

/// `docs/api.yaml#GET /a`, or the path alone.
pub fn binding_text(s: &FlowStep) -> String {
    match &s.section {
        Some(sec) => format!("{}#{sec}", s.doc),
        None => s.doc.clone(),
    }
}

/// How a step's items read in one line: "2 items: 1 done, 1 held."
pub fn items_text(items: &[StepItem]) -> String {
    if items.is_empty() {
        return "No item changes this file.".into();
    }
    let mut counts: Vec<(String, usize)> = Vec::new();
    for i in items {
        let l = item_status(i).label().to_lowercase();
        match counts.iter_mut().find(|(x, _)| *x == l) {
            Some((_, n)) => *n += 1,
            None => counts.push((l, 1)),
        }
    }
    let parts: Vec<String> = counts.iter().map(|(l, n)| format!("{n} {l}")).collect();
    format!(
        "{}: {}.",
        super::plural(items.len(), "item", "items"),
        parts.join(", ")
    )
}

/// What the page says of a flow doc's read: not read yet, or how many steps at which commit.
pub fn read_text(f: &FlowOverlay) -> String {
    let Some(c) = &f.commit else {
        return "Ingest has not read this file yet, so no step shows.".into();
    };
    let short: String = c.chars().take(7).collect();
    let read = format!(
        "{} bound {}, read at {short}.",
        f.steps.len(),
        if f.steps.len() == 1 { "step" } else { "steps" }
    );
    match &f.error {
        Some(e) => {
            format!(
                "{read} The latest read failed ({e}); these are the steps of the read before it."
            )
        }
        None => read,
    }
}

/// The flow doc on GitHub at the commit ingest read, when the feature's source is GitHub.
pub fn flow_href(source: Option<&str>, f: &FlowOverlay) -> Option<String> {
    spec_href(source, &f.repo, &f.path, f.commit.as_deref())
}

/// The status as the page puts it: the mark is shown and hidden from a screen reader.
pub fn step_words(s: &FlowStep) -> (&'static str, &'static str) {
    (s.status.glyph(), s.status.label())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn overlay() -> Value {
        json!([{
            "a": 4, "repo": "GetFelix/KBL", "path": "docs/flows/share-view.mmd", "title": "Sharing\u{202e} a view",
            "commit": "7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3",
            "steps": [
                {"id": "Open", "doc": "api/views.yaml", "section": "GET /views/{id}", "a": 2, "status": "in_progress",
                 "items": [
                    {"item": "fv-4", "title": "Share a link", "stage": "ready", "stale": false},
                    {"item": "fv-2", "title": "Test it", "stage": "done", "stale": false},
                    {"item": "fv-9", "title": "Another", "stage": "ready", "stale": false}
                 ]},
                {"id": "Tell", "doc": "docs/notify.md", "a": null, "items": [], "status": "warp_speed"}
            ]
        }, {"a": "not a number"}])
    }

    #[test]
    fn the_flows_read_leniently_and_plainly() {
        let f = parse_flows(Some(&overlay()));
        assert_eq!(f.len(), 1, "a row this build does not read is left out");
        assert_eq!(f[0].title, "Sharing a view");
        assert_eq!(f[0].steps[0].status, StepStatus::InProgress);
        assert_eq!(
            f[0].steps[1].status,
            StepStatus::NoItems,
            "an unknown status reads as no items"
        );
        assert_eq!(f[0].steps[1].a, None);
        assert!(parse_flows(None).is_empty());
        assert!(parse_flows(Some(&json!({"no": "list"}))).is_empty());
    }

    #[test]
    fn a_step_says_its_binding_and_counts_its_items_by_status() {
        let f = parse_flows(Some(&overlay()));
        let s = &f[0].steps[0];
        assert_eq!(binding_text(s), "api/views.yaml#GET /views/{id}");
        assert_eq!(binding_text(&f[0].steps[1]), "docs/notify.md");
        assert_eq!(items_text(&s.items), "3 items: 2 ready, 1 done.");
        assert_eq!(items_text(&[]), "No item changes this file.");
        assert_eq!(step_words(s), ("◐", "In progress"));
    }

    #[test]
    fn a_flow_says_how_it_was_read_and_links_to_github_only_from_github() {
        let mut f = parse_flows(Some(&overlay())).remove(0);
        assert_eq!(read_text(&f), "2 bound steps, read at 7c1e9a4.");
        assert_eq!(
            flow_href(Some("github"), &f).as_deref(),
            Some(
                "https://github.com/GetFelix/KBL/blob/7c1e9a4b2d3f405162738495a6b7c8d9e0f1a2b3/docs/flows/share-view.mmd"
            )
        );
        assert_eq!(flow_href(Some("jira"), &f), None);
        f.error = Some("bad_syntax".into());
        assert!(read_text(&f).ends_with(
            "The latest read failed (bad_syntax); these are the steps of the read before it."
        ));
        f.commit = None;
        assert_eq!(
            read_text(&f),
            "Ingest has not read this file yet, so no step shows."
        );
    }
}
