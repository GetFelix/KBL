//! The rules every Felix Agents program shares: what a run's resources are
//! called, what a record on the run log looks like, and what a task is.
//!
//! `kbl-mcp`, `kbl-run` and `kbl-tool` link this crate, and the viewer
//! uses it as WebAssembly, so nothing here touches the clock, the network or
//! the file system. Only [`legacy_env`] reads the environment, once, at startup.
//!
//! - [`codec`]: JSON encode and decode for everything below.
//! - [`names`]: the run id and key rules, and the nine resources of a run.
//! - [`artifact`]: content-hash ids for big payloads, and the inline limit.
//! - [`content`]: a short text kept inline, or a pointer to an artifact.
//! - [`doc_read`]: the bounded summary of a doc's file, the same in ingest and in the dashboard.
//! - [`model_form`] and [`api_form`]: the editor's forms for JSON Schema and OpenAPI docs, as text edits.
//! - [`spec_marks`]: a Markdown doc's sections and `kbl` markers, the marker edit and the line diff of two versions.
//! - [`callgraph`]: the `kbl-callgraph/1` file CI writes from a SCIP index, its checks, and the code edges, overlaps and slice derived from it.
//! - [`flow`]: a Mermaid flow doc's `%% kbl` step bindings and its diagram as the list form reads it.
//! - [`task`]: the task that goes on the tasks stream.
//! - [`record`]: one record per step on the run log.
//! - [`work`]: the records on `work.events`, and the key shapes of items, edges, context and budgets.
//! - [`work_fold`]: the pure fold from a prefix of `work.events` to item state, with snapshots.
//! - [`overlap`]: open items that expect to touch the same files, from their `files` context entries.
//! - [`org`]: the records on `org.events`: teams, people, roles, agents, sources, grants, and token hashes.
//! - [`org_fold`]: the fold from `org.events` to the tables the tracker serves teams from.
//! - [`story`]: an item's decisions by phase with their edits and evidence, and the flags where claims and recorded steps disagree.
//! - [`legacy_env`]: the old `AGENTS_` variable names, adopted at startup.
//! - [`redact`]: known secret patterns, cut from what an agent reports before it is written.
//! - [`sealed`]: a connection's secret sealed to its ingest workers' keys, opened only by them.
//! - [`stored`]: the values kept in the results, leases and presence caches.

pub mod api_form;
pub mod architecture;
pub mod artifact;
pub mod callgraph;
pub mod codec;
pub mod content;
pub mod doc_read;
pub mod flow;
pub mod graph;
pub mod intake;
pub mod lease;
pub mod legacy_env;
pub mod model_form;
pub mod names;
pub mod org;
pub mod org_fold;
pub mod overlap;
pub mod provenance;
pub mod record;
pub mod redact;
pub mod replay;
pub mod sealed;
pub mod spec_marks;
pub mod stored;
pub mod story;
pub mod task;
pub mod triage_policy;
pub mod work;
pub mod work_fold;
