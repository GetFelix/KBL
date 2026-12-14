//! Which project an item's work belongs to: the one rule the tracker's filter,
//! `work_context` and the dashboard read (docs/design/kbl-builds-kbl.md,
//! "Project identity and dashboard state").

use super::*;

/// Ancestors a walk visits. A parent is set at creation and never changes, so
/// there is no cycle; `max_depth` is a `u8`, so 256 reaches the root.
pub const MAX_ANCESTORS: usize = 256;

/// Where work happens: a source and its repository (`owner/name` on GitHub and
/// GitLab, `org/project` on Azure DevOps), within the team whose log this is.
/// Two targets that differ only in case are one project, because the sources
/// compare those names without regard to case; `repo` keeps the case of the
/// target it was made from, for display.
#[derive(Debug, Clone, Serialize)]
pub struct Project {
    pub source: String,
    pub repo: String,
    /// `source:repo` in lower case, the identity two projects compare by.
    pub key: String,
}

impl Project {
    pub fn of(t: &Target) -> Self {
        Self {
            source: t.source.clone(),
            repo: t.repo.clone(),
            key: format!("{}:{}", t.source, t.repo).to_ascii_lowercase(),
        }
    }
}

impl PartialEq for Project {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

impl Eq for Project {}

/// One project's open items, and how many sit in each stage.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ProjectCount {
    /// None for the items with no target anywhere in their ancestry, which the
    /// global view lists as Unassigned and no project counts.
    pub project: Option<Project>,
    pub open: u64,
    pub stages: Vec<(Stage, u64)>,
}

impl State {
    /// `item` and its ancestors, item first. Empty when the item is unknown.
    pub fn ancestry(&self, item: &ItemId) -> Vec<ItemId> {
        let mut chain = Vec::new();
        let mut at = Some(item);
        while let Some(i) = at.filter(|_| chain.len() < MAX_ANCESTORS) {
            let Some(it) = self.items.get(i) else { break };
            chain.push(i.clone());
            at = it.parent.as_ref();
        }
        chain
    }

    /// The target of the nearest of the item and its ancestors that has one. Ingest
    /// sets it on the root; a prerequisite moved to another repo carries its own.
    pub fn target_of(&self, item: &ItemId) -> Option<&Target> {
        self.ancestry(item)
            .iter()
            .find_map(|id| self.items[id].target.as_ref())
    }

    /// The project the item's work belongs to, or None when nothing in its
    /// ancestry names a target. Never guessed from anything else.
    pub fn project_of(&self, item: &ItemId) -> Option<Project> {
        self.target_of(item).map(Project::of)
    }

    /// The open items of each project, projects in key order and the unassigned
    /// last. A project shows once it has an item, open or not, so a project whose
    /// work is all done still lists with zero.
    pub fn project_counts(&self) -> Vec<ProjectCount> {
        let mut by: BTreeMap<String, ProjectCount> = BTreeMap::new();
        let mut none = ProjectCount {
            project: None,
            open: 0,
            stages: Vec::new(),
        };
        for it in self.items.values() {
            let project = self.project_of(&it.id);
            let count = match &project {
                Some(p) => by.entry(p.key.clone()).or_insert_with(|| ProjectCount {
                    project: project.clone(),
                    open: 0,
                    stages: Vec::new(),
                }),
                None => &mut none,
            };
            if it.closed.is_some() {
                continue;
            }
            count.open += 1;
            if let Some(stage) = self.stage(&it.id) {
                match count.stages.iter_mut().find(|(s, _)| *s == stage) {
                    Some((_, n)) => *n += 1,
                    None => count.stages.push((stage, 1)),
                }
            }
        }
        let mut out: Vec<ProjectCount> = by.into_values().collect();
        if none.open > 0 {
            out.push(none);
        }
        out
    }
}
