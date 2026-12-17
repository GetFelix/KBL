//! "Since you were last here": what moved between a viewer's last-seen mark and now. The mark is
//! the log offset plus a one-line state per root item, kept on the viewer's machine only, so the
//! diff is a fold over recorded fields and never leaves it. Ported from the TypeScript page's `seen.ts`.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::model::ItemRow;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum SinceKind {
    Question,
    Red,
    Merged,
    Done,
}

impl SinceKind {
    pub fn key(self) -> &'static str {
        match self {
            SinceKind::Question => "question",
            SinceKind::Red => "red",
            SinceKind::Merged => "merged",
            SinceKind::Done => "done",
        }
    }

    fn line(self) -> &'static str {
        match self {
            SinceKind::Question => "New question",
            SinceKind::Red => "Check failed",
            SinceKind::Merged => "PR merged",
            SinceKind::Done => "Done",
        }
    }
}

/// One line of the block. `offset` is the log offset when the fold records one.
#[derive(Clone, Debug, PartialEq)]
pub struct SinceEntry {
    pub kind: SinceKind,
    pub item: String,
    pub title: String,
    pub offset: Option<f64>,
}

/// Where the viewer last looked: the log head then, and each root item's stage, pull request
/// phase and need.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mark {
    pub offset: f64,
    pub items: BTreeMap<String, String>,
    /// When it was saved (ms), so an old mark of another room or person can be pruned.
    pub saved: f64,
    /// The mark dropped roots past `MARK_ROOTS`; an item missing from it is then unknown, not new.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub capped: bool,
}

/// The most roots a mark remembers, newest stage change first.
pub const MARK_ROOTS: usize = 2000;
/// A mark nobody saved to for this long is removed when another is saved.
pub const MARK_KEEP_MS: f64 = 90.0 * 86_400_000.0;
/// Where every viewer's marks are kept, as one map from `seen_key` to mark.
pub const STORE_KEY: &str = "kbl.app.seen";

fn is_root(i: &ItemRow) -> bool {
    i.root || i.parent.is_none()
}

fn state_of(i: &ItemRow) -> String {
    format!(
        "{}|{}|{}",
        i.stage,
        i.pr_phase.as_deref().unwrap_or(""),
        i.needs.as_deref().unwrap_or("")
    )
}

/// The mark for now: what the viewer has seen once they dismiss.
pub fn mark_of(items: &[ItemRow], offset: f64, saved: f64) -> Mark {
    let mut roots: Vec<&ItemRow> = items.iter().filter(|i| is_root(i)).collect();
    let capped = roots.len() > MARK_ROOTS;
    if capped {
        roots.sort_by(|a, b| {
            b.stage_since_ms
                .unwrap_or(0.0)
                .total_cmp(&a.stage_since_ms.unwrap_or(0.0))
                .then_with(|| a.id.cmp(&b.id))
        });
        roots.truncate(MARK_ROOTS);
    }
    Mark {
        offset,
        saved,
        items: roots.iter().map(|i| (i.id.clone(), state_of(i))).collect(),
        capped,
    }
}

/// What changed on root items since `mark`. A question is new when its own offset is past the
/// mark's; the rest are a stage, phase or need that differs from the one marked. The same items
/// and mark give the same entries.
pub fn since_last(items: &[ItemRow], mark: &Mark) -> Vec<SinceEntry> {
    let mut out = Vec::new();
    for i in items.iter().filter(|i| is_root(i)) {
        let mut add = |kind, offset| {
            out.push(SinceEntry {
                kind,
                item: i.id.clone(),
                title: i.title.clone(),
                offset,
            })
        };
        let asks = matches!(i.needs.as_deref(), Some("question" | "unclear"));
        if let Some(q) = i.question.filter(|q| asks && *q > mark.offset) {
            add(SinceKind::Question, Some(q));
        }
        let was = mark.items.get(&i.id);
        // Past the cap an absent item is unknown, so only its own question offset can say it is new.
        if was.is_none() && mark.capped {
            continue;
        }
        let was = was.map(String::as_str).unwrap_or("||");
        let mut parts = was.split('|');
        let (stage, phase, needs) = (
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
            parts.next().unwrap_or(""),
        );
        if i.needs.as_deref() == Some("check_failed") && needs != "check_failed" {
            add(SinceKind::Red, None);
        }
        if i.pr_phase.as_deref() == Some("merged") && phase != "merged" {
            add(SinceKind::Merged, None);
        }
        if i.stage == "done" && stage != "done" {
            add(SinceKind::Done, None);
        }
    }
    out.sort_by(|a, b| {
        a.kind
            .cmp(&b.kind)
            .then_with(|| a.offset.unwrap_or(0.0).total_cmp(&b.offset.unwrap_or(0.0)))
            .then_with(|| a.item.cmp(&b.item))
    });
    out
}

/// A line built from the item's fields, never prose: `PR merged: <title>`.
pub fn since_text(e: &SinceEntry) -> String {
    format!("{}: {}", e.kind.line(), e.title)
}

/// The key of one viewer's mark: per gateway host, room and person, each part escaped so none can
/// collide with another.
pub fn seen_key(host: &str, room: &str, person: &str) -> String {
    [host, room, person]
        .iter()
        .map(|p| p.replace('%', "%25").replace(':', "%3A"))
        .collect::<Vec<_>>()
        .join(":")
}

/// Where the TypeScript page kept the same viewer's mark: one key per gateway host, room and
/// person, each part encoded as `encodeURIComponent` does.
pub fn legacy_key(host: &str, room: &str, person: &str) -> String {
    let parts: Vec<String> = [host, room, person]
        .iter()
        .map(|p| super::signin::encode_component(p))
        .collect();
    format!("kbl.dashboard.seen:{}", parts.join(":"))
}

/// A mark the TypeScript page saved, or None when it does not read.
pub fn read_legacy(raw: Option<&str>) -> Option<Mark> {
    let m: Mark = serde_json::from_str(raw?).ok()?;
    (m.offset.is_finite() && m.saved.is_finite()).then_some(m)
}

/// The stored marks, dropping any that do not read. A damaged value reads as none.
pub fn read_marks(raw: Option<&str>) -> BTreeMap<String, Mark> {
    let Some(raw) = raw else {
        return BTreeMap::new();
    };
    let Ok(serde_json::Value::Object(map)) = serde_json::from_str(raw) else {
        return BTreeMap::new();
    };
    map.into_iter()
        .filter_map(|(k, v)| {
            let m: Mark = serde_json::from_value(v).ok()?;
            (m.offset.is_finite() && m.saved.is_finite()).then_some((k, m))
        })
        .collect()
}

/// The stored marks with `mark` saved under `key`, and other viewers' marks last saved more than
/// `MARK_KEEP_MS` before it removed.
pub fn with_mark(mut marks: BTreeMap<String, Mark>, key: &str, mark: Mark) -> String {
    marks.retain(|k, m| k == key || m.saved > mark.saved - MARK_KEEP_MS);
    marks.insert(key.to_string(), mark);
    serde_json::to_string(&marks).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mark_from_the_typescript_page_carries_over() {
        assert_eq!(
            legacy_key("gw.example.com:443", "kbl room", "a@b.c"),
            "kbl.dashboard.seen:gw.example.com%3A443:kbl%20room:a%40b.c"
        );
        let m = read_legacy(Some(
            r#"{"offset":41,"saved":5,"items":{"KBL-1":"build||"}}"#,
        ))
        .unwrap();
        assert_eq!(m.offset, 41.0);
        assert!(!m.capped);
        assert_eq!(m.items.get("KBL-1").map(String::as_str), Some("build||"));
        assert_eq!(read_legacy(Some("{\"offset\":\"x\"}")), None);
        assert_eq!(read_legacy(None), None);
    }
    use crate::logic::group_by::tests_support::item;

    fn at(id: &str, stage: &str) -> ItemRow {
        let mut i = item(id);
        i.stage = stage.into();
        i.root = true;
        i
    }

    #[test]
    fn since_lists_what_moved_on_roots_after_the_mark() {
        let before = vec![at("a", "working"), at("b", "in_review"), at("c", "working")];
        let mark = mark_of(&before, 10.0, 0.0);
        let mut now = before.clone();
        now[0].stage = "done".into();
        now[1].pr_phase = Some("merged".into());
        now[2].needs = Some("question".into());
        now[2].question = Some(12.0);
        let mut old_q = at("d", "working");
        old_q.needs = Some("question".into());
        old_q.question = Some(4.0);
        now.push(old_q);
        let mut red = at("e", "working");
        red.needs = Some("check_failed".into());
        now.push(red);
        let mut child = at("f", "done");
        child.root = false;
        child.parent = Some("a".into());
        now.push(child);
        let got: Vec<String> = since_last(&now, &mark).iter().map(since_text).collect();
        assert_eq!(
            got,
            [
                "New question: c",
                "Check failed: e",
                "PR merged: b",
                "Done: a"
            ]
        );
        assert!(since_last(&now, &mark_of(&now, 20.0, 0.0)).is_empty());
    }

    #[test]
    fn a_capped_mark_says_nothing_of_items_it_did_not_keep() {
        let mut mark = mark_of(&[at("a", "working")], 10.0, 0.0);
        mark.capped = true;
        let mut b = at("b", "done");
        b.pr_phase = Some("merged".into());
        assert!(since_last(&[b], &mark).is_empty());
    }

    #[test]
    fn marks_round_trip_and_old_ones_are_pruned() {
        let day = 86_400_000.0;
        let key = seen_key("h:1", "room", "gabriel");
        assert_eq!(key, "h%3A1:room:gabriel");
        let old = mark_of(&[], 1.0, 0.0);
        let mut marks = BTreeMap::new();
        marks.insert("x".to_string(), old.clone());
        marks.insert("y".to_string(), mark_of(&[], 1.0, 80.0 * day));
        let raw = with_mark(marks, &key, mark_of(&[at("a", "ready")], 5.0, 100.0 * day));
        let back = read_marks(Some(&raw));
        assert!(!back.contains_key("x"));
        assert!(back.contains_key("y"));
        assert_eq!(back[&key].items["a"], "ready||");
        assert!(read_marks(Some("not json")).is_empty());
        assert!(read_marks(Some(r#"{"k":{"offset":"x"}}"#)).is_empty());
    }
}
