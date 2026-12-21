//! Call graphs and slices ingest stores, and what a person reads of them
//! (docs/design/spec-editor.md#call-graph).
//!
//! Ingest checks a call-graph file and sends it here; the tracker checks it
//! again with the same [`callgraph::parse`] and stores it in the team cache
//! under its digest, split in parts over 1 MiB, with the commit and counts it
//! found beside it. A `code_index_read` must name a file stored so, with the
//! same commit and counts, and a `code_analysis_read` a stored slice that
//! agrees with it, as a `spec_fetched` must name a stored copy. Neither the
//! tracker nor ingest computes a call graph: CI writes it.

use std::collections::HashMap;
use std::sync::Arc;

use kbl_core::artifact::{ArtifactId, Stored, parts_of};
use kbl_core::callgraph::{self, CallGraph, Slice};

use super::*;

/// Parsed graphs kept for search, newest first.
const CACHED_GRAPHS: usize = 2;
/// Symbol searches one person may make in [`SEARCH_WINDOW`].
pub(crate) const SEARCHES_PER_WINDOW: u32 = 60;
const SEARCH_WINDOW: Duration = Duration::from_secs(60);
/// People whose search counts are kept; past it the oldest window is dropped.
const MAX_SEARCHERS: usize = 1024;

/// What the tracker keeps in memory for code: parsed graphs for search, and
/// each person's searches this window.
#[derive(Default)]
pub(super) struct CodeCache {
    graphs: Vec<(String, Arc<CallGraph>)>,
    searches: HashMap<Key, (Instant, u32)>,
}

impl CodeCache {
    fn graph(&mut self, digest: &str) -> Option<Arc<CallGraph>> {
        let at = self.graphs.iter().position(|(d, _)| d == digest)?;
        let hit = self.graphs.remove(at);
        let g = hit.1.clone();
        self.graphs.insert(0, hit);
        Some(g)
    }

    fn keep(&mut self, digest: &str, graph: Arc<CallGraph>) {
        self.graphs.retain(|(d, _)| d != digest);
        self.graphs.insert(0, (digest.to_owned(), graph));
        self.graphs.truncate(CACHED_GRAPHS);
    }

    /// Counts one search by `person`; false when the window is spent.
    fn search_allowed(&mut self, person: &Key, now: Instant) -> bool {
        if self.searches.len() >= MAX_SEARCHERS && !self.searches.contains_key(person) {
            self.searches
                .retain(|_, (start, _)| now.duration_since(*start) < SEARCH_WINDOW);
            if self.searches.len() >= MAX_SEARCHERS {
                return false;
            }
        }
        let e = self.searches.entry(person.clone()).or_insert((now, 0));
        if now.duration_since(e.0) >= SEARCH_WINDOW {
            *e = (now, 0);
        }
        if e.1 >= SEARCHES_PER_WINDOW {
            return false;
        }
        e.1 += 1;
        true
    }
}

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
}

/// The cache name of a stored call-graph file (or its manifest) or a part of it.
pub(super) fn index_name(id: &str) -> String {
    format!("callgraph:{id}")
}

/// The commit and counts the tracker found in a stored call-graph file.
fn index_meta_name(digest: &str) -> String {
    format!("callgraph-meta:{digest}")
}

fn slice_name(id: &str) -> String {
    format!("slice:{id}")
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
struct IndexMeta {
    commit: String,
    symbols: u64,
    edges: u64,
}

/// The `(item, on)` pairs of a slice's reasons, which must be the record's edges.
fn slice_pairs(s: &Slice) -> Vec<(&ItemId, &ItemId)> {
    s.paths.iter().map(|p| (&p.item, &p.on)).collect()
}

impl<B: Broker> Tracker<B> {
    /// Stores `bytes` under `prefix` by their digest, in parts over 1 MiB.
    /// The same bytes twice store once.
    pub(super) async fn put_blob(
        &self,
        prefix: fn(&str) -> String,
        bytes: Vec<u8>,
    ) -> Result<ArtifactId, Error> {
        let digest = ArtifactId::of(&bytes);
        let stored = Stored::of(bytes).map_err(|_| refused("too_large"))?;
        let mut head = None;
        for (id, blob) in stored.blobs {
            if id == stored.id {
                head = Some(blob);
                continue;
            }
            self.io(
                None,
                self.0.broker.cursor_put(&prefix(id.as_str()), blob, None),
            )
            .await
            .map_err(Error::Felix)?;
        }
        let head = head.expect("a stored blob has a head");
        self.io(
            None,
            self.0
                .broker
                .cursor_put(&prefix(digest.as_str()), head, None),
        )
        .await
        .map_err(Error::Felix)?;
        Ok(digest)
    }

    /// The bytes stored under `prefix` for `digest`, joined from their parts,
    /// or none when missing, over `max` or not the bytes of the digest.
    pub(super) async fn get_blob(
        &self,
        prefix: fn(&str) -> String,
        digest: &str,
        max: usize,
    ) -> Result<Option<Vec<u8>>, Error> {
        let get = |name: String| async move {
            self.io(None, self.0.broker.cursor_get(&name))
                .await
                .map_err(Error::Felix)
                .map(|got| got.map(|(bytes, _)| bytes))
        };
        let Some(head) = get(prefix(digest)).await? else {
            return Ok(None);
        };
        let bytes = match parts_of(&head) {
            None => head,
            Some(Err(_)) => return Ok(None),
            Some(Ok(parts)) => {
                let mut joined = Vec::new();
                for part in parts {
                    match get(prefix(part.as_str())).await? {
                        Some(b) if part.matches(&b) && joined.len() + b.len() <= max => {
                            joined.extend_from_slice(&b);
                        }
                        _ => return Ok(None),
                    }
                }
                joined
            }
        };
        Ok((bytes.len() <= max && ArtifactId::of(&bytes).as_str() == digest).then_some(bytes))
    }

    /// Whether `repo` is one some open feature, of `source` when the worker is
    /// tied to one, reads code in, and no closed source is among them.
    fn code_repo_wanted(
        state: &State,
        repo: &str,
        source: Option<&str>,
        closed: Option<&Shut>,
    ) -> bool {
        state.features.iter().any(|(id, f)| {
            let Some(t) = state.items.get(id).and_then(|i| i.target.as_ref()) else {
                return false;
            };
            f.closed.is_none()
                && source.is_none_or(|s| s == t.source)
                && !closed.is_some_and(|c| c.contains(&format!("{}:{repo}", t.source)))
                && state.code_work(id).iter().any(|w| w.repo == repo)
        })
    }

    /// `POST /v1/ingest/callgraphs`: checks a call-graph file ingest read for
    /// `repo` at `commit` and stores it. Answers with its digest and counts,
    /// which the `code_index_read` that follows must carry.
    pub(crate) async fn ingest_callgraph_put(
        &self,
        source: Option<&str>,
        closed: Option<&Shut>,
        repo: &str,
        commit: &str,
        bytes: Vec<u8>,
    ) -> Result<Value, Error> {
        if bytes.len() > callgraph::MAX_INDEX_BYTES {
            return Err(refused("too_large"));
        }
        self.begin().await?;
        {
            let core = self.0.core.lock().await;
            if !Self::code_repo_wanted(&core.state, repo, source, closed)
                && !Self::drift_repo_wanted(&core.state, repo, source, closed)
            {
                return Err(refused("not_wanted"));
            }
        }
        let graph = callgraph::parse(&bytes, Some(commit)).map_err(|c| refused(c.as_str()))?;
        let meta = IndexMeta {
            commit: commit.to_owned(),
            symbols: graph.nodes.len() as u64,
            edges: graph.edges.len() as u64,
        };
        drop(graph);
        let digest = self.put_blob(index_name, bytes).await?;
        let meta_bytes = serde_json::to_vec(&meta).expect("plain data serializes");
        self.io(
            None,
            self.0
                .broker
                .cursor_put(&index_meta_name(digest.as_str()), meta_bytes, None),
        )
        .await
        .map_err(Error::Felix)?;
        // A tree read at the same commit, now or later, gives the repo's drift.
        let drift = match self.drift_index_put(repo, commit, digest.as_str()).await {
            Ok(()) => self.drift_write(repo, commit).await,
            Err(e) => {
                tracing::warn!(repo, error = %e, "noting the newest call graph failed");
                "unavailable"
            }
        };
        Ok(json!({
            "digest": digest,
            "symbols": meta.symbols,
            "edges": meta.edges,
            "drift": drift,
        }))
    }

    async fn index_meta(&self, digest: &str) -> Result<Option<IndexMeta>, Error> {
        let got = self
            .io(None, self.0.broker.cursor_get(&index_meta_name(digest)))
            .await
            .map_err(Error::Felix)?;
        Ok(got.and_then(|(b, _)| serde_json::from_slice(&b).ok()))
    }

    /// `POST /v1/ingest/slices`: stores a slice ingest built for an open
    /// feature against a stored call graph. Answers with its digest.
    pub(crate) async fn ingest_slice_put(
        &self,
        source: Option<&str>,
        closed: Option<&Shut>,
        bytes: Vec<u8>,
    ) -> Result<Value, Error> {
        let slice = callgraph::parse_slice(&bytes).ok_or_else(|| refused("bad_slice"))?;
        self.begin().await?;
        {
            let core = self.0.core.lock().await;
            let open = core
                .state
                .features
                .get(&slice.feature)
                .is_some_and(|f| f.closed.is_none());
            let target = core
                .state
                .items
                .get(&slice.feature)
                .and_then(|i| i.target.as_ref());
            let own = target.map(|t| t.source.as_str());
            if let Some(c) = closed.filter(|c| c.team_bound())
                && !target.is_some_and(|t| c.has_target(&t.source, &t.repo))
            {
                return Err(refused("source_closed"));
            }
            if !open {
                return Err(refused("not_a_feature"));
            }
            if source.is_some() && own != source {
                return Err(refused("wrong_source"));
            }
        }
        if self.index_meta(&slice.index).await?.is_none() {
            return Err(refused("no_such_index"));
        }
        let digest = self.put_blob(slice_name, bytes).await?;
        Ok(json!({ "digest": digest }))
    }

    /// What a code record must find stored: the call-graph file with its
    /// commit and counts, or a slice that agrees with the analysis.
    pub(super) async fn check_code_record(&self, record: &WorkRecord) -> Result<(), Error> {
        match record {
            WorkRecord::CodeIndexRead {
                commit,
                digest: Some(digest),
                symbols,
                edges,
                ..
            } => {
                let want = IndexMeta {
                    commit: commit.clone(),
                    symbols: *symbols,
                    edges: *edges,
                };
                match self.index_meta(digest).await? {
                    Some(meta) if meta == want => Ok(()),
                    _ => Err(refused("no_such_index")),
                }
            }
            WorkRecord::CodeAnalysisRead {
                item,
                repo,
                index,
                edges,
                slice,
                ..
            } => {
                let Some(bytes) = self
                    .get_blob(slice_name, slice, callgraph::MAX_SLICE_BYTES)
                    .await?
                else {
                    return Err(refused("no_such_slice"));
                };
                let s = callgraph::parse_slice(&bytes).ok_or_else(|| refused("no_such_slice"))?;
                let pairs: Vec<(&ItemId, &ItemId)> =
                    edges.iter().map(|e| (&e.item, &e.on)).collect();
                if s.feature != *item
                    || s.repo != *repo
                    || s.index != *index
                    || slice_pairs(&s) != pairs
                {
                    return Err(refused("slice_mismatch"));
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }

    /// A tied worker writes `code_index_read` only for a repo one of its
    /// source's open features reads code in.
    pub(super) fn code_index_source_ok(
        state: &State,
        record: &WorkRecord,
        source: Option<&str>,
    ) -> bool {
        match record {
            WorkRecord::CodeIndexRead { repo, .. } => {
                Self::code_repo_wanted(state, repo, source, None)
            }
            _ => true,
        }
    }

    /// The graph of `digest`, from the cache or read back and checked.
    async fn graph(&self, digest: &str) -> Result<Option<Arc<CallGraph>>, Error> {
        if let Some(g) = self.0.code.lock().expect("code lock").graph(digest) {
            return Ok(Some(g));
        }
        let Some(bytes) = self
            .get_blob(index_name, digest, callgraph::MAX_INDEX_BYTES)
            .await?
        else {
            return Ok(None);
        };
        let Ok(graph) = callgraph::parse(&bytes, None) else {
            return Ok(None);
        };
        let graph = Arc::new(graph);
        self.0
            .code
            .lock()
            .expect("code lock")
            .keep(digest, graph.clone());
        Ok(Some(graph))
    }

    /// `POST /v1/work/features/code/symbols`: the symbols of `repo`'s index
    /// in force that start with `query`, at most [`callgraph::MAX_SEARCH`].
    /// Any person of the team; each person's searches are rate limited.
    pub(crate) async fn feature_code_symbols(
        &self,
        person: &Key,
        feature: &ItemId,
        repo: &str,
        query: &str,
    ) -> Result<Value, Error> {
        if query.len() > kbl_core::work::MAX_SYMBOL || query.chars().any(char::is_control) {
            return Err(Error::Invalid(format!(
                "query is at most {} bytes of text",
                kbl_core::work::MAX_SYMBOL
            )));
        }
        let allowed = self
            .0
            .code
            .lock()
            .expect("code lock")
            .search_allowed(person, Instant::now());
        if !allowed {
            return Err(refused("rate_limited"));
        }
        self.begin().await?;
        let read = {
            let core = self.0.core.lock().await;
            let s = &core.state;
            if !s.features.contains_key(feature) {
                return Err(refused("not_a_feature"));
            }
            if !s.code_work(feature).iter().any(|w| w.repo == repo) {
                return Err(refused("unknown_repo"));
            }
            s.code_indexes.get(repo).and_then(|i| i.read.clone())
        };
        let Some(read) = read else {
            return Ok(json!({ "repo": repo, "index": null, "symbols": [] }));
        };
        let Some(graph) = self.graph(&read.digest).await? else {
            return Err(refused("no_such_index"));
        };
        let symbols: Vec<Value> = graph
            .search(query, callgraph::MAX_SEARCH)
            .into_iter()
            .map(|n| json!({ "symbol": n.symbol, "file": n.file, "line": n.line }))
            .collect();
        Ok(json!({
            "repo": repo,
            "index": { "commit": read.commit, "digest": read.digest },
            "symbols": symbols,
        }))
    }

    /// `POST /v1/work/features/code/slice`: the slice of the current analysis
    /// of `feature`'s code in `repo`, for the call-graph view. Any person of
    /// the team, as the page that shows the edges it explains.
    pub(crate) async fn feature_code_slice(
        &self,
        feature: &ItemId,
        repo: &str,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let digest = {
            let core = self.0.core.lock().await;
            let s = &core.state;
            if !s.features.contains_key(feature) {
                return Err(refused("not_a_feature"));
            }
            s.code_current(feature)
                .into_iter()
                .find(|(r, _)| *r == repo)
                .map(|(_, c)| c.slice.clone())
        };
        let Some(digest) = digest else {
            return Ok(json!({ "repo": repo, "slice": null }));
        };
        let slice = self
            .get_blob(slice_name, &digest, callgraph::MAX_SLICE_BYTES)
            .await?
            .and_then(|b| callgraph::parse_slice(&b))
            .ok_or_else(|| refused("no_such_slice"))?;
        Ok(json!({ "repo": repo, "digest": digest, "slice": slice }))
    }
}

/// The code part of the docs page: per repo the index in force, the links,
/// whether the analysis is current, and the overlaps on open items.
pub(super) fn code_page(s: &State, feature: &ItemId) -> Value {
    let Some(f) = s.features.get(feature) else {
        return Value::Null;
    };
    let current = s.code_current(feature);
    let repos: Vec<Value> = s
        .code_work(feature)
        .into_iter()
        .map(|w| {
            let index = s.code_indexes.get(&w.repo);
            let analysis = current.iter().find(|(r, _)| *r == w.repo).map(|(_, c)| {
                json!({
                    "at": c.at,
                    "edges": c.edges.len(),
                    "overlaps": c.overlaps.len(),
                    "slice": c.slice,
                })
            });
            json!({
                "repo": w.repo,
                "index": index.and_then(|i| i.read.as_ref()).map(|r| json!({
                    "commit": r.commit,
                    "digest": r.digest,
                    "symbols": r.symbols,
                    "edges": r.edges,
                    "at": r.at,
                })),
                "error": index.filter(|i| i.failing()).and_then(|i| i.error.as_ref()).map(|e| json!({
                    "code": e.code,
                    "commit": e.commit,
                    "at": e.at,
                })),
                "analysis": analysis,
                "analysed": w.analysed,
            })
        })
        .collect();
    let links: Vec<Value> = f
        .docs
        .item_code
        .iter()
        .flat_map(|(item, list)| {
            let title = s.items.get(item).map(|i| i.title.clone());
            list.iter().map(move |c| {
                json!({
                    "item": item,
                    "title": title,
                    "repo": c.repo,
                    "symbol": c.symbol,
                    "by": c.by,
                    "proposal": c.proposal,
                })
            })
        })
        .collect();
    let overlaps: Vec<Value> = s
        .code_overlaps(feature)
        .into_iter()
        .map(|(a, b, symbol)| json!({ "a": a, "b": b, "symbol": symbol }))
        .collect();
    json!({
        "repos": repos,
        "links": links,
        "overlaps": overlaps,
        "version": f.docs.code_version,
    })
}

/// The code part of what the analysis agent reads: per repo the index in
/// force or why the last read failed, the links, and the code overlaps. The
/// agent proposes `item_code` links from this; it computes no call graph.
pub(super) fn agent_code(s: &State, feature: &ItemId) -> Value {
    let Some(f) = s.features.get(feature) else {
        return Value::Null;
    };
    let repos: Vec<Value> = s
        .code_work(feature)
        .into_iter()
        .map(|w| {
            json!({
                "repo": w.repo,
                "commit": w.index.as_ref().map(|(c, _)| c),
                "error": w.error.as_ref().map(|(_, code)| code),
                "analysed": w.analysed,
            })
        })
        .collect();
    let links: Vec<Value> = f
        .docs
        .item_code
        .iter()
        .flat_map(|(item, list)| {
            list.iter()
                .map(move |c| json!({ "item": item, "repo": c.repo, "symbol": c.symbol }))
        })
        .collect();
    let overlaps: Vec<Value> = s
        .code_overlaps(feature)
        .into_iter()
        .map(|(a, b, symbol)| json!({ "a": a, "b": b, "symbol": symbol }))
        .collect();
    json!({ "repos": repos, "links": links, "overlaps": overlaps })
}
