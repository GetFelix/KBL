//! Ingest's state as one entry per source, `ingest/state/{source}`. The poll
//! works on one [`State`]; this merges the held sources' entries for it and
//! splits it again to save, writing only the entries that changed.
//! Design: docs/design/sources.md#state-leases-and-workers.

use std::collections::BTreeMap;

use anyhow::{Context as _, Result, anyhow};
use serde_json::Value;

use crate::state::State;
use crate::tracker_api::Saved;

/// The most one source's state may take, as the tracker enforces it.
pub(crate) const MAX_ENTRY_BYTES: usize = 4 << 20;

/// The tracker's state entries.
pub(crate) trait Store: Send + Sync {
    fn get(&self, name: &str) -> impl Future<Output = Result<Saved>> + Send;

    /// Writes `name` if its version is still `version` (none: absent).
    fn put(
        &self,
        name: &str,
        state: &Value,
        version: Option<u64>,
    ) -> impl Future<Output = Result<u64>> + Send;

    fn delete(&self, name: &str, version: u64) -> impl Future<Output = Result<()>> + Send;
}

/// The entry name of `repo` under `vendor`. GitHub, GitLab and Azure DevOps
/// ignore case in names, so a change of spelling keeps the same entry.
pub(crate) fn source_id(vendor: &str, repo: &str) -> String {
    match vendor {
        "jira" => format!("{vendor}:{repo}"),
        _ => format!("{vendor}:{}", repo.to_ascii_lowercase()),
    }
}

/// The repo an upstream id is in: `owner/repo#7`, `KEY-7`, or either with a
/// `source:` prefix.
fn repo_of(id: &str) -> Option<&str> {
    if let Some((repo, _)) = id.split_once('#') {
        return Some(repo.split_once(':').map_or(repo, |(_, r)| r));
    }
    let id = id.split_once(':').map_or(id, |(_, r)| r);
    let (project, n) = id.rsplit_once('-')?;
    (!n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())).then_some(project)
}

/// Which entry each part of a state goes to. A part whose repo is none of
/// `sources` goes to the first of them, so it is not lost.
struct Homes<'a> {
    vendor: &'a str,
    sources: &'a [String],
    /// Rule name to the repo it reads.
    rules: &'a BTreeMap<String, String>,
}

impl Homes<'_> {
    fn repo(&self, repo: Option<&str>) -> String {
        repo.map(|r| source_id(self.vendor, r))
            .filter(|s| self.sources.contains(s))
            .unwrap_or_else(|| self.sources[0].clone())
    }

    fn id(&self, id: &str) -> String {
        self.repo(repo_of(id))
    }

    fn rule(&self, rule: &str) -> String {
        self.repo(self.rules.get(rule).map(String::as_str))
    }
}

/// Splits `state` into one per source of `sources`, each a whole entry.
fn split(state: State, homes: &Homes<'_>) -> BTreeMap<String, State> {
    // The cursors of the passes over everything go in every entry, so
    // whichever sources a worker holds next, it goes on from there.
    let blank = State {
        reconcile_after: state.reconcile_after.clone(),
        features_after: state.features_after.clone(),
        deploy_turns: state.deploy_turns,
        ..State::default()
    };
    let mut out: BTreeMap<String, State> = homes
        .sources
        .iter()
        .map(|s| (s.clone(), blank.clone()))
        .collect();
    macro_rules! spread {
        ($field:ident, $home:expr) => {
            for (k, v) in state.$field {
                let home: String = $home(&k, &v);
                if let Some(part) = out.get_mut(&home) {
                    part.$field.insert(k, v);
                }
            }
        };
    }
    macro_rules! spread_set {
        ($field:ident, $home:expr) => {
            for k in state.$field {
                let home: String = $home(&k);
                if let Some(part) = out.get_mut(&home) {
                    part.$field.insert(k);
                }
            }
        };
    }
    spread!(cursors, |k: &String, _: &_| homes.repo(Some(k)));
    spread!(selectors, |k: &String, _: &_| homes.rule(k));
    spread!(need_maps, |k: &String, _: &_| homes.rule(k));
    spread!(stalled, |k: &String, _: &_| homes.repo(Some(k)));
    spread!(items, |k: &String, _: &_| homes.id(k));
    spread_set!(waiting, |k: &String| homes.id(k));
    spread!(decisions, |k: &String, _: &_| homes.id(k));
    spread!(awaiting, |k: &String, _: &_| homes.id(k));
    spread!(opened, |_: &String, v: &String| homes.id(v));
    spread!(reruns, |k: &String, _: &_| homes.id(k));
    spread!(mains, |k: &String, _: &_| homes.repo(Some(k)));
    spread!(deploys_seen, |k: &String, _: &_| homes.id(k));
    spread!(deploys_known, |k: &String, _: &_| homes.repo(Some(k)));
    spread_set!(reverts_refused, |k: &String| homes.id(k));
    out
}

/// Adds `part` to `into`. `own` says whether a key belongs to `part`'s source,
/// which then wins over a copy another entry kept for it.
fn merge(into: &mut State, part: State, own: impl Fn(&str) -> bool) {
    macro_rules! join {
        ($field:ident) => {
            for (k, v) in part.$field {
                if own(&k) || !into.$field.contains_key(&k) {
                    into.$field.insert(k, v);
                }
            }
        };
    }
    join!(cursors);
    join!(selectors);
    join!(need_maps);
    join!(stalled);
    join!(items);
    join!(decisions);
    join!(awaiting);
    join!(opened);
    join!(reruns);
    join!(mains);
    join!(deploys_seen);
    join!(deploys_known);
    into.waiting.extend(part.waiting);
    into.reverts_refused.extend(part.reverts_refused);
    into.cursor = into.cursor.take().or(part.cursor);
    into.reconcile_after = into.reconcile_after.take().max(part.reconcile_after);
    into.features_after = into.features_after.take().max(part.features_after);
    into.deploy_turns = into.deploy_turns.max(part.deploy_turns);
}

/// One entry as last read or written.
#[derive(Clone)]
struct Entry {
    version: Option<u64>,
    value: Value,
}

/// What one load read, which the next save is checked against.
#[derive(Default)]
pub(crate) struct Loaded {
    entries: BTreeMap<String, Entry>,
    generation: u64,
}

impl Loaded {
    /// The sources the last load read, with the size of each entry and how
    /// many items it holds.
    pub(crate) fn sizes(&self) -> Vec<(String, usize, usize)> {
        self.entries
            .iter()
            .map(|(s, e)| {
                let bytes = if e.value.is_null() {
                    0
                } else {
                    e.value.to_string().len()
                };
                let items = e.value["items"].as_object().map_or(0, serde_json::Map::len);
                (s.clone(), bytes, items)
            })
            .collect()
    }
}

/// Splits the one blob an older build kept for `vendor` into per-source
/// entries, then deletes it. Each entry is only created, so a second worker
/// doing the same, or one that already saved newer state, is left alone.
async fn split_old<S: Store>(
    store: &S,
    vendor: &str,
    sources: &[String],
    rules: &BTreeMap<String, String>,
) -> Result<()> {
    let (Some(old), Some(version)) = store.get(vendor).await? else {
        return Ok(());
    };
    let mut state: State =
        serde_json::from_value(old).context("the saved ingest state is unreadable")?;
    let mut repos: Vec<String> = rules.values().cloned().collect();
    repos.sort();
    repos.dedup();
    state.migrate(&repos);
    // Every repo the blob or the rules name gets its own entry, held or not.
    let mut all: Vec<String> = repos
        .iter()
        .map(String::as_str)
        .chain(state.cursors.keys().map(String::as_str))
        .chain(state.items.keys().filter_map(|k| repo_of(k)))
        .map(|r| source_id(vendor, r))
        .chain(sources.iter().cloned())
        .collect();
    all.sort();
    all.dedup();
    let homes = Homes {
        vendor,
        sources: &all,
        rules,
    };
    for (source, part) in split(state, &homes) {
        let value = serde_json::to_value(&part)?;
        if let Err(e) = store.put(&source, &value, None).await
            && store.get(&source).await?.1.is_none()
        {
            // Not there, so it was not a lost race: keep the old blob.
            return Err(e.context(format!("split the saved state into {source}")));
        }
    }
    store.delete(vendor, version).await
}

/// Reads the entries of `sources` as one state.
pub(crate) async fn load<S: Store>(
    store: &S,
    vendor: &str,
    sources: &[String],
    rules: &BTreeMap<String, String>,
    loaded: &mut Loaded,
) -> Result<Saved> {
    loaded.entries.clear();
    loaded.generation += 1;
    if sources.is_empty() {
        return Ok((None, Some(loaded.generation)));
    }
    split_old(store, vendor, sources, rules).await?;
    let mut merged = State::default();
    let mut any = false;
    for source in sources {
        let (value, version) = store.get(source).await?;
        let value = value.unwrap_or(Value::Null);
        if !value.is_null() {
            let part: State = serde_json::from_value(value.clone())
                .with_context(|| format!("the saved state of {source} is unreadable"))?;
            merge(&mut merged, part, |k| {
                repo_of(k).is_some_and(|r| source_id(vendor, r) == *source)
                    || source_id(vendor, k) == *source
            });
            any = true;
        }
        loaded
            .entries
            .insert(source.clone(), Entry { version, value });
    }
    let state = any.then(|| serde_json::to_value(&merged)).transpose()?;
    Ok((state, Some(loaded.generation)))
}

/// Saves the merged `state` back into the entries `loaded` read, writing the
/// ones that changed. One entry refused, such as for a lost lease, does not
/// keep the others from being written.
pub(crate) async fn save<S: Store>(
    store: &S,
    vendor: &str,
    rules: &BTreeMap<String, String>,
    state: &Value,
    version: Option<u64>,
    loaded: &mut Loaded,
) -> Result<u64> {
    anyhow::ensure!(
        version == Some(loaded.generation),
        "stale_state: the state was loaded again since"
    );
    let state: State = serde_json::from_value(state.clone())?;
    let sources: Vec<String> = loaded.entries.keys().cloned().collect();
    if sources.is_empty() {
        return Ok(loaded.generation);
    }
    let homes = Homes {
        vendor,
        sources: &sources,
        rules,
    };
    let mut failed = None;
    for (source, part) in split(state, &homes) {
        let value = serde_json::to_value(&part)?;
        let entry = loaded
            .entries
            .get_mut(&source)
            .ok_or_else(|| anyhow!("no entry for {source}"))?;
        if entry.value == value || (entry.value.is_null() && part == State::default()) {
            continue;
        }
        match store.put(&source, &value, entry.version).await {
            Ok(v) => {
                entry.version = Some(v);
                entry.value = value;
            }
            Err(e) => failed = Some(e.context(format!("save the state of {source}"))),
        }
    }
    match failed {
        Some(e) => Err(e),
        None => Ok(loaded.generation),
    }
}

#[cfg(test)]
mod tests;
