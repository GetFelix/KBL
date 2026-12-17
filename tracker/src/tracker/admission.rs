//! Queue triage for issues already imported (docs/design/kbl-builds-kbl.md,
//! "First-run experience", and #596). Under `propose` an imported issue waits in
//! Triage for a person and no agent work is queued; changing the rule later
//! re-reads nothing. This gives a project's waiting roots the triage and augment
//! items `admit` would have written, with the same ids, so a retry creates
//! nothing twice, and rechecks each root on write, so a decision made after the
//! preview stands.
use std::collections::BTreeSet;

use kbl_core::names::{ItemId, Key};
use kbl_core::work::{Actor, Target, WorkKind, WorkRecord};
use kbl_core::work_fold::{Project, Stage, State};
use serde_json::{Value, json};

use super::{Broker, Error, Tracker};

/// Roots one call lists or queues; the answer says when there are more.
pub(crate) const MAX_BACKFILL: usize = 200;

/// Longest title a queued item takes, as ingest cuts it.
const MAX_TITLE: usize = 200;

/// The children `admit` writes for a root, in order: suffix, kind, key, title.
const CHILDREN: [(&str, WorkKind, &str, &str); 2] = [
    ("t", WorkKind::Triage, "triage", "Triage"),
    ("a", WorkKind::Augment, "augment", "Augment"),
];

/// Why a root is not queued now, or None when it is waiting for a person
/// with no agent work: imported, open, in Triage (not accepted, not held, not
/// needing a person for something else) and with no children.
fn not_waiting(
    s: &State,
    imported: &BTreeSet<&ItemId>,
    project: &Project,
    id: &ItemId,
) -> Option<&'static str> {
    let Some(it) = s.items.get(id) else {
        return Some("unknown");
    };
    if !imported.contains(id) || it.parent.is_some() {
        return Some("not_imported");
    }
    if s.project_of(id).as_ref() != Some(project) {
        return Some("other_project");
    }
    if it.closed.is_some() {
        return Some("closed");
    }
    if !it.children.is_empty() {
        return Some("already_queued");
    }
    // An outside author's issue is read by a person before any agent sees
    // it, so a bulk queue never sweeps one in (format 49).
    if it.outside_author {
        return Some("outside_author");
    }
    if s.stage(id) != Some(Stage::Triage) {
        return Some("decided");
    }
    None
}

fn cut(title: &str) -> String {
    let mut end = title.len().min(MAX_TITLE);
    while !title.is_char_boundary(end) {
        end -= 1;
    }
    title[..end].to_owned()
}

impl<B: Broker> Tracker<B> {
    /// The project's imported roots waiting for a person with no agent work
    /// queued: what `admission_backfill` would queue, in upstream id order.
    pub(crate) async fn admission_preview(&self, project: &Target) -> Result<Value, Error> {
        let project = checked(project)?;
        self.begin().await?;
        let core = self.0.core.lock().await;
        let s = &core.state;
        let imported: BTreeSet<&ItemId> = s.imported().map(|(_, _, i)| i).collect();
        let waiting: Vec<&ItemId> = imported
            .iter()
            .copied()
            .filter(|id| not_waiting(s, &imported, &project, id).is_none())
            .collect();
        let total = waiting.len();
        let items: Vec<Value> = waiting
            .iter()
            .take(MAX_BACKFILL)
            .map(|id| json!({ "item": id, "title": s.items[*id].title }))
            .collect();
        Ok(
            json!({ "project": project.key, "waiting": total, "items": items, "more": total > MAX_BACKFILL }),
        )
    }

    /// Gives each named root the triage and augment items `admit` writes, with
    /// the same ids, if it is still waiting now. A root decided, closed or
    /// queued since the preview is skipped with why; one whose items the fold
    /// refuses is failed with why. `person` is recorded as who queued them.
    pub(crate) async fn admission_backfill(
        &self,
        person: Key,
        project: &Target,
        items: Vec<ItemId>,
    ) -> Result<Value, Error> {
        let project = checked(project)?;
        if items.is_empty() || items.len() > MAX_BACKFILL {
            return Err(Error::Invalid(format!(
                "name 1 to {MAX_BACKFILL} roots from the preview"
            )));
        }
        self.begin().await?;
        let mut created = Vec::new();
        let mut skipped = Vec::new();
        let mut failed = Vec::new();
        let mut seen = BTreeSet::new();
        {
            let mut core = self.0.core.lock().await;
            for id in items {
                if !seen.insert(id.clone()) {
                    continue;
                }
                // Rechecked under the lock that writes, so nothing decided since the preview is undone.
                let why = {
                    let s = &core.state;
                    let imported: BTreeSet<&ItemId> = s.imported().map(|(_, _, i)| i).collect();
                    not_waiting(s, &imported, &project, &id)
                };
                if let Some(why) = why {
                    skipped.push(json!({ "item": id, "why": why }));
                    continue;
                }
                let title = core.state.items[&id].title.clone();
                let mut wrote = Vec::new();
                let mut refused = None;
                for (suffix, work, key, label) in CHILDREN {
                    let child = ItemId::new(format!("{id}-{suffix}"))
                        .map_err(|e| Error::Invalid(e.to_string()))?;
                    let record = WorkRecord::Proposed {
                        item: child.clone(),
                        parent: Some(id.clone()),
                        key: Key::new(key).expect("a fixed key"),
                        work,
                        title: cut(&format!("{label}: {title}")),
                        review: None,
                    };
                    match self
                        .append(&mut core, Actor::Person, person.clone(), record)
                        .await
                    {
                        Ok(_) => wrote.push(child),
                        // The same id as admit's: written by an earlier try, which is as good.
                        Err(Error::Refused { why }) if why == "duplicate" => {}
                        Err(Error::Refused { why }) => {
                            refused = Some(why);
                            break;
                        }
                        Err(e) => return Err(e),
                    }
                }
                match refused {
                    Some(why) => failed.push(json!({ "item": id, "why": why, "written": wrote })),
                    None if wrote.is_empty() => {
                        skipped.push(json!({ "item": id, "why": "already_queued" }));
                    }
                    None => created.push(json!({ "item": id, "queued": wrote })),
                }
            }
        }
        self.sync_ready().await;
        Ok(json!({ "created": created, "skipped": skipped, "failed": failed }))
    }
}

fn checked(t: &Target) -> Result<Project, Error> {
    if !t.is_project() {
        return Err(Error::Invalid(
            "project must name a source and an owner/name repo".into(),
        ));
    }
    Ok(Project::of(t))
}
