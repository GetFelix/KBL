//! Test doubles: GitHub answers recorded in `fixtures/` and replayed by URL,
//! and a tracker that runs the real fold. Nothing here reaches the network.

use std::collections::{BTreeMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use anyhow::Result;
use kbl_core::names::{ItemId, Key};
use kbl_core::work::{Actor, WorkLogged, WorkRecord};
use kbl_core::work_fold::State;
use serde_json::{Value, json};

use crate::github::{Req, Res, Transport};
use crate::tracker_api::{
    Appended, DecideRelay, FeatureQuery, Flake, Listed, Prerequisite, ProofRelay, Relayed, Root,
    Saved, Tracker, UpDoc, UpFeature, UpProposal, UpSpec, UpWriteBack,
};

/// The Fake tracker's clock at offset zero: 2027-01-15T08:00:00Z.
pub(crate) const CLOCK_START_MS: u64 = 1_800_000_000_000;

pub(crate) fn fixture(name: &str) -> Value {
    let path = format!("{}/fixtures/{name}.json", env!("CARGO_MANIFEST_DIR"));
    serde_json::from_str(&std::fs::read_to_string(&path).expect(&path)).expect(&path)
}

/// The recorded issue with fields replaced.
pub(crate) fn issue(number: u64, edit: impl FnOnce(&mut Value)) -> Value {
    let mut v = fixture("issue");
    v["number"] = json!(number);
    v["html_url"] = json!(format!("https://github.com/GetFelix/felix/issues/{number}"));
    edit(&mut v);
    v
}

pub(crate) fn labels(v: &mut Value, names: &[&str]) {
    v["labels"] = names.iter().map(|n| json!({ "name": n })).collect();
}

pub(crate) fn ok(body: Value) -> Res {
    Res {
        status: 200,
        headers: BTreeMap::new(),
        body,
    }
}

pub(crate) fn status(code: u16, headers: &[(&str, &str)]) -> Res {
    Res {
        status: code,
        headers: headers
            .iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect(),
        body: Value::Null,
    }
}

/// An answer that never comes: the lease fence cut the request after it
/// was sent, so it may have landed.
pub(crate) fn cut() -> Res {
    status(0, &[])
}

struct Route {
    method: &'static str,
    contains: String,
    answers: VecDeque<Res>,
    /// A listing served 100 to a page, with GitHub's `Link` header.
    items: Option<Vec<Value>>,
    /// Once this page has been served, the listing becomes the given items,
    /// as when a comment is deleted between two page fetches.
    then: Option<(usize, Vec<Value>)>,
}

/// The page `url` asks for of `items`, as GitHub answers it.
fn page_of(url: &str, items: &[Value]) -> Res {
    const PER_PAGE: usize = 100;
    let (base, query) = url.split_once('?').unwrap_or((url, ""));
    let page: usize = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("page=")?.parse().ok())
        .unwrap_or(1);
    let per_page: usize = query
        .split('&')
        .find_map(|kv| kv.strip_prefix("per_page=")?.parse().ok())
        .unwrap_or(PER_PAGE);
    let last = items.len().div_ceil(per_page).max(1);
    let mut res = ok(Value::Array(
        items
            .iter()
            .skip((page - 1) * per_page)
            .take(per_page)
            .cloned()
            .collect(),
    ));
    // GitHub's own headers: no `prev` or `first` on the first page, no
    // `next` or `last` on the last, and no header at all for one page.
    let at = |n: usize| format!("<{base}?per_page={per_page}&page={n}>");
    let mut link = Vec::new();
    if page > 1 {
        link.push(format!("{}; rel=\"prev\"", at(page - 1)));
        link.push(format!("{}; rel=\"first\"", at(1)));
    }
    if page < last {
        link.push(format!("{}; rel=\"next\"", at(page + 1)));
        link.push(format!("{}; rel=\"last\"", at(last)));
    }
    if !link.is_empty() {
        res.headers.insert("link".into(), link.join(", "));
    }
    res
}

#[derive(Default)]
struct Net {
    routes: Vec<Route>,
    sent: Vec<Req>,
}

/// Architecture files sent to the tracker: repo, commit and files.
pub(crate) type ArchitectureSent = (String, String, Vec<(String, String)>);

/// GitHub as recorded. The last answer of a route repeats; a URL with no route gets a 404.
#[derive(Clone, Default)]
pub(crate) struct Script(Arc<Mutex<Net>>);

impl Script {
    /// Answers requests whose URL contains `contains`, replacing earlier answers for the same pair.
    /// A `contains` ending in `$` matches only a URL that ends with the rest.
    pub(crate) fn on(&self, method: &'static str, contains: &str, answer: Res) {
        let mut net = self.0.lock().unwrap();
        net.routes
            .retain(|r| !(r.method == method && r.contains == contains));
        net.routes.push(Route {
            method,
            contains: contains.to_owned(),
            answers: VecDeque::from([answer]),
            then: None,
            items: None,
        });
    }

    /// Like `on`, with answers given in turn; the last one repeats.
    pub(crate) fn on_seq(&self, method: &'static str, contains: &str, answers: Vec<Res>) {
        let mut net = self.0.lock().unwrap();
        net.routes
            .retain(|r| !(r.method == method && r.contains == contains));
        net.routes.push(Route {
            method,
            contains: contains.to_owned(),
            answers: VecDeque::from(answers),
            then: None,
            items: None,
        });
    }

    /// Answers requests whose URL contains `contains` with the page of `items`
    /// the URL names, 100 to a page, replacing earlier answers.
    pub(crate) fn on_paged(&self, method: &'static str, contains: &str, items: Vec<Value>) {
        let mut net = self.0.lock().unwrap();
        net.routes
            .retain(|r| !(r.method == method && r.contains == contains));
        net.routes.push(Route {
            method,
            contains: contains.to_owned(),
            answers: VecDeque::new(),
            then: None,
            items: Some(items),
        });
    }

    /// Like [`Script::on_paged`], but once `page` has been served the listing
    /// becomes `then`, as when a comment is deleted between two page fetches.
    pub(crate) fn on_paged_then(
        &self,
        method: &'static str,
        contains: &str,
        items: Vec<Value>,
        page: usize,
        then: Vec<Value>,
    ) {
        self.on_paged(method, contains, items);
        let mut net = self.0.lock().unwrap();
        let route = net
            .routes
            .iter_mut()
            .find(|r| r.method == method && r.contains == contains)
            .expect("route");
        route.then = Some((page, then));
    }

    pub(crate) fn sent(&self) -> Vec<Req> {
        self.0.lock().unwrap().sent.clone()
    }

    /// Requests that change something on GitHub.
    pub(crate) fn writes(&self) -> Vec<String> {
        self.sent()
            .iter()
            .filter(|r| r.method != "GET")
            .map(|r| format!("{} {}", r.method, r.url))
            .collect()
    }
}

impl Transport for Script {
    async fn send(&self, req: Req) -> Result<Res> {
        let mut net = self.0.lock().unwrap();
        net.sent.push(req.clone());
        let best = net
            .routes
            .iter_mut()
            .filter(|r| {
                r.method == req.method
                    && match r.contains.strip_suffix('$') {
                        Some(end) => req.url.ends_with(end),
                        None => req.url.contains(&r.contains),
                    }
            })
            .max_by_key(|r| r.contains.len());
        let res = match best {
            Some(r) if r.items.is_some() => {
                let res = page_of(&req.url, r.items.as_deref().unwrap());
                if let Some((page, _)) = &r.then
                    && req.url.contains(&format!("page={page}"))
                {
                    r.items = r.then.take().map(|(_, items)| items);
                }
                res
            }
            Some(r) if r.answers.len() > 1 => r.answers.pop_front().unwrap(),
            Some(r) => r.answers[0].clone(),
            None => status(404, &[]),
        };
        if res.status == 0 {
            return Err(crate::lease::FenceClosed("request cancelled".into()).into());
        }
        Ok(res)
    }
}

struct Inner {
    log: Vec<(u64, WorkLogged)>,
    state: State,
    saved: Option<(Value, u64)>,
    save_fails: bool,
    /// Every append fails, as when the tracker cannot be reached.
    append_fails: bool,
    /// Appends of this record kind fail; every other kind lands.
    fail_kind: Option<&'static str>,
    /// Records of this kind are refused, as a log below their format does.
    refuse_kind: Option<&'static str>,
    /// The roots omit `closed_by_merge`, as a tracker that predates it.
    old_tracker: bool,
    /// A root the roots list shows as due for auto-merge, whatever the fold
    /// says, so the merge step can be driven without opening a lane gate.
    forced_merge: Option<(ItemId, crate::tracker_api::RootAutoMerge)>,
    roots_calls: usize,
    race_next_save: bool,
    saves_left: Option<usize>,
    /// Writes (appends and saves) that still land before the process dies;
    /// every later one fails, as if it had stopped between two writes.
    writes_left: Option<usize>,
    /// The next append lands and its reply is lost.
    lose_next_append_reply: bool,
    /// The edges ingest's own `linked` made, as the tracker tracks them.
    ingest_edges: HashSet<(ItemId, ItemId)>,
    /// `linked` records ingest sent, written or refused.
    links_sent: usize,
    /// Appends the fold refused.
    refused: usize,
    /// The roots listing shows closed items as open.
    roots_show_open: bool,
    /// Spec copies stored, by artifact id.
    specs: BTreeMap<String, String>,
    docs: BTreeMap<String, String>,
    /// Call-graph files stored, by artifact id, with their commit.
    graphs: BTreeMap<String, (String, Vec<u8>)>,
    /// Slices stored, by artifact id.
    slices: BTreeMap<String, Vec<u8>>,
    /// Architecture files sent, by repo: the commit and the files, in order.
    architectures: Vec<ArchitectureSent>,
    /// Requests' architecture sent: the request, head, base and whether the
    /// base files came with it.
    structures: Vec<(String, String, String, bool)>,
    /// Base commits whose tree the tracker holds, so it does not ask for
    /// their files.
    known_bases: HashSet<String>,
    /// People who hold the decider grant right now, as the org log would say.
    deciders: HashSet<String>,
    /// Commands relayed to `/v1/ingest/decide` and `/v1/ingest/logins/prove`.
    decides_sent: usize,
    /// The tracker's clock runs this far ahead of its log.
    ahead_ms: u64,
    /// The listing leaves out every mapping, as one taken before they landed.
    hide_mappings: bool,
    /// Answers to the next relayed commands, in turn, instead of the fold's.
    replies: VecDeque<Result<Relayed, &'static str>>,
}

/// A tracker that folds what it is given, so a record the real fold would refuse is refused here.
#[derive(Clone)]
pub(crate) struct Fake(Arc<Mutex<Inner>>);

impl Default for Fake {
    fn default() -> Self {
        Fake(Arc::new(Mutex::new(Inner {
            log: Vec::new(),
            state: State::default(),
            saved: None,
            save_fails: false,
            append_fails: false,
            fail_kind: None,
            refuse_kind: None,
            old_tracker: false,
            forced_merge: None,
            roots_calls: 0,
            race_next_save: false,
            saves_left: None,
            writes_left: None,
            lose_next_append_reply: false,
            ingest_edges: HashSet::new(),
            links_sent: 0,
            refused: 0,
            roots_show_open: false,
            specs: BTreeMap::new(),
            docs: BTreeMap::new(),
            graphs: BTreeMap::new(),
            slices: BTreeMap::new(),
            architectures: Vec::new(),
            structures: Vec::new(),
            known_bases: HashSet::new(),
            deciders: HashSet::new(),
            decides_sent: 0,
            ahead_ms: 0,
            hide_mappings: false,
            replies: VecDeque::new(),
        })))
    }
}

impl Fake {
    fn push(&self, by: &str, actor: Actor, record: WorkRecord) -> Result<(), String> {
        let mut i = self.0.lock().unwrap();
        let offset = i.log.len() as u64;
        let logged = WorkLogged::new(
            CLOCK_START_MS + offset + i.ahead_ms,
            Key::new(by).unwrap(),
            actor,
            record,
        );
        let absent = match &logged.record {
            WorkRecord::Linked { item, to } => !i.state.edges.contains(&(item.clone(), to.clone())),
            _ => false,
        };
        i.state.try_apply(offset, &logged).map_err(|r| {
            serde_json::to_value(r)
                .unwrap()
                .as_str()
                .unwrap()
                .to_owned()
        })?;
        match &logged.record {
            WorkRecord::Linked { item, to } if by == "ingest-gh" => {
                if absent {
                    i.ingest_edges.insert((item.clone(), to.clone()));
                }
            }
            WorkRecord::Linked { item, to } | WorkRecord::Unlinked { item, to } => {
                i.ingest_edges.remove(&(item.clone(), to.clone()));
            }
            WorkRecord::Prerequisite {
                item, prerequisite, ..
            } => {
                i.ingest_edges.remove(&(item.clone(), prerequisite.clone()));
            }
            _ => {}
        }
        i.log.push((offset, logged));
        Ok(())
    }

    /// A person's record under their own name, which must be accepted.
    pub(crate) fn person_as(&self, by: &str, record: WorkRecord) {
        self.push(by, Actor::Person, record).expect("accepted");
    }

    /// Whether `by` holds the decider grant from now on, as the org log says.
    pub(crate) fn grant(&self, by: &str, held: bool) {
        let mut i = self.0.lock().unwrap();
        if held {
            i.deciders.insert(by.to_owned());
        } else {
            i.deciders.remove(by);
        }
    }

    /// Commands the worker relayed to the tracker.
    /// The architecture files sent, in order: repo, commit and files.
    pub(crate) fn architectures(&self) -> Vec<ArchitectureSent> {
        self.0.lock().unwrap().architectures.clone()
    }

    /// The commits of the call graphs stored, in digest order.
    pub(crate) fn graph_commits(&self) -> Vec<String> {
        self.0
            .lock()
            .unwrap()
            .graphs
            .values()
            .map(|(c, _)| c.clone())
            .collect()
    }

    /// Requests' architecture sent, in order: request, head, base and
    /// whether the base files came with it.
    pub(crate) fn structures(&self) -> Vec<(String, String, String, bool)> {
        self.0.lock().unwrap().structures.clone()
    }

    /// The tracker holds the tree at `base`: it does not ask for its files,
    /// and reads it as having none.
    pub(crate) fn know_base(&self, base: &str) {
        self.0.lock().unwrap().known_bases.insert(base.to_owned());
    }

    pub(crate) fn relays(&self) -> usize {
        self.0.lock().unwrap().decides_sent
    }

    /// The tracker's clock now: a little after the last record.
    fn now_locked(&self, i: &Inner) -> u64 {
        CLOCK_START_MS + i.log.len() as u64 + 100_000 + i.ahead_ms
    }

    /// The tracker's clock moves `ms` on.
    pub(crate) fn advance(&self, ms: u64) {
        self.0.lock().unwrap().ahead_ms += ms;
    }

    /// The feature listing leaves out every login mapping while `hide` is set.
    pub(crate) fn hide_mappings(&self, hide: bool) {
        self.0.lock().unwrap().hide_mappings = hide;
    }

    /// The next relayed command gets this answer (an error is a transport
    /// failure) and reaches no fold.
    pub(crate) fn reply_next(&self, reply: Result<Relayed, &'static str>) {
        self.0.lock().unwrap().replies.push_back(reply);
    }

    /// An agent's record, which must be accepted.
    pub(crate) fn agent(&self, by: &str, record: WorkRecord) {
        self.push(by, Actor::Agent, record).expect("accepted");
    }

    /// The tracker's own record, which must be accepted.
    pub(crate) fn tracker(&self, record: WorkRecord) {
        self.push("tracker", Actor::Tracker, record)
            .expect("accepted");
    }

    /// A person accepts the root's triage, which an admitted root waits for before it is ready.
    pub(crate) fn accept(&self, item: &kbl_core::names::ItemId) {
        self.person(WorkRecord::Accepted {
            item: item.clone(),
            tier: None,
            triage_skipped: None,
            admitted_by: None,
        });
    }

    /// A person's record, which must be accepted.
    pub(crate) fn person(&self, record: WorkRecord) {
        self.push("gabriel", Actor::Person, record)
            .expect("accepted");
    }

    pub(crate) fn kinds(&self) -> Vec<&'static str> {
        self.0
            .lock()
            .unwrap()
            .log
            .iter()
            .map(|(_, l)| l.record.kind())
            .collect()
    }

    pub(crate) fn records(&self) -> Vec<WorkRecord> {
        let inner = self.0.lock().unwrap();
        inner.log.iter().map(|(_, l)| l.record.clone()).collect()
    }

    pub(crate) fn count(&self, kind: &str) -> usize {
        self.kinds().iter().filter(|k| **k == kind).count()
    }

    /// The roots listing shows closed items as open, as a tracker that
    /// lags the log would.
    pub(crate) fn roots_show_closed_as_open(&self) {
        self.0.lock().unwrap().roots_show_open = true;
    }

    /// Appends from ingest that the fold refused.
    pub(crate) fn refused(&self) -> usize {
        self.0.lock().unwrap().refused
    }

    pub(crate) fn state(&self) -> State {
        self.0.lock().unwrap().state.clone()
    }

    /// The item imported for an upstream id.
    pub(crate) fn item_of(&self, upstream: &str) -> ItemId {
        self.state()
            .imported()
            .find(|(_, u, _)| *u == upstream)
            .map(|(_, _, i)| i.clone())
            .unwrap_or_else(|| panic!("{upstream} is not imported"))
    }

    /// The ingest state as last saved.
    pub(crate) fn saved_state(&self) -> crate::state::State {
        let i = self.0.lock().unwrap();
        serde_json::from_value(i.saved.clone().expect("saved").0).unwrap()
    }

    /// The ingest state as last saved, if it was saved at all.
    pub(crate) fn try_saved(&self) -> Option<crate::state::State> {
        let i = self.0.lock().unwrap();
        i.saved
            .as_ref()
            .map(|(v, _)| serde_json::from_value(v.clone()).unwrap())
    }

    /// Saved state written by an older version, in its own form.
    pub(crate) fn seed_saved(&self, state: Value) {
        self.0.lock().unwrap().saved = Some((state, 1));
    }

    /// The saved state as JSON, exactly as written.
    pub(crate) fn saved_raw(&self) -> Value {
        self.0.lock().unwrap().saved.clone().expect("saved").0
    }

    /// Another ingest process saves just before this one's next save, so
    /// that save is stale.
    pub(crate) fn race_next_save(&self) {
        self.0.lock().unwrap().race_next_save = true;
    }

    /// The next `n` saves work and every one after is refused.
    pub(crate) fn fail_saves_after(&self, n: usize) {
        self.0.lock().unwrap().saves_left = Some(n);
    }

    /// Every later save is refused.
    pub(crate) fn fail_saves(&self) {
        self.0.lock().unwrap().save_fails = true;
    }

    /// Saves work again after `fail_saves`.
    pub(crate) fn allow_saves(&self) {
        let mut i = self.0.lock().unwrap();
        i.save_fails = false;
        i.saves_left = None;
    }

    /// The process dies after `n` more writes. `restart` brings it back.
    pub(crate) fn crash_after_writes(&self, n: usize) {
        self.0.lock().unwrap().writes_left = Some(n);
    }

    /// Every pending fault is gone.
    pub(crate) fn restart(&self) {
        let mut i = self.0.lock().unwrap();
        i.writes_left = None;
        i.lose_next_append_reply = false;
        i.race_next_save = false;
    }

    /// The next append lands, and ingest is told it failed.
    pub(crate) fn lose_next_append_reply(&self) {
        self.0.lock().unwrap().lose_next_append_reply = true;
    }

    /// A person's record, if the fold accepts it.
    pub(crate) fn try_person(&self, record: WorkRecord) -> bool {
        self.push("gabriel", Actor::Person, record).is_ok()
    }

    /// Whether every later append fails, as if the tracker went away.
    pub(crate) fn fail_appends(&self, fail: bool) {
        self.0.lock().unwrap().append_fails = fail;
    }

    /// Appends of one record kind are refused, as a log below its format
    /// would. `None` lifts it.
    pub(crate) fn refuse_kind(&self, kind: Option<&'static str>) {
        self.0.lock().unwrap().refuse_kind = kind;
    }

    /// Appends of one record kind fail, as if the tracker went away between
    /// two writes. `None` lifts it.
    pub(crate) fn fail_kind(&self, kind: Option<&'static str>) {
        self.0.lock().unwrap().fail_kind = kind;
    }

    /// The roots lack `closed_by_merge`, as from a tracker that predates it.
    /// Lists `item` as due for auto-merge with `due`, whatever the fold says.
    pub(crate) fn force_auto_merge(&self, item: &ItemId, due: crate::tracker_api::RootAutoMerge) {
        self.0.lock().unwrap().forced_merge = Some((item.clone(), due));
    }

    pub(crate) fn act_as_old_tracker(&self) {
        self.0.lock().unwrap().old_tracker = true;
    }

    /// Ingest's saved state is lost, as if the cache entry expired.
    pub(crate) fn forget_saved(&self) {
        self.0.lock().unwrap().saved = None;
    }
}

impl Fake {
    fn spend_write(&self) -> Result<()> {
        let mut i = self.0.lock().unwrap();
        if let Some(left) = i.writes_left.as_mut() {
            anyhow::ensure!(*left > 0, "the process died");
            *left -= 1;
        }
        Ok(())
    }

    /// How many times ingest listed the roots.
    pub(crate) fn links_sent(&self) -> usize {
        self.0.lock().unwrap().links_sent
    }

    pub(crate) fn roots_calls(&self) -> usize {
        self.0.lock().unwrap().roots_calls
    }

    fn root_list(&self) -> Vec<Root> {
        let i = self.0.lock().unwrap();
        i.state
            .imported()
            .map(|(source, up, item)| {
                let it = &i.state.items[item];
                Root {
                    item: item.clone(),
                    source: source.to_owned(),
                    upstream_id: up.to_owned(),
                    stage: serde_json::to_value(i.state.stage(item))
                        .unwrap()
                        .as_str()
                        .unwrap()
                        .to_owned(),
                    closed: it.closed.is_some() && !i.roots_show_open,
                    closed_by_sync: it.closed_by_sync,
                    closed_by_merge: (!i.old_tracker)
                        .then_some(it.closed == Some(kbl_core::work_fold::Closure::Merged)),
                    left_scope_by_sync: it.left_scope_by_sync,
                    reopened_by: it.reopened_by,
                    has_children: !it.children.is_empty(),
                    pr: it.pr.clone(),
                    claimed_at_ms: it.first_claim_ms,
                    pr_status: it.pr_status.clone(),
                    waiting_runs: i
                        .state
                        .waiting_runs(item)
                        .map(|(item, url)| crate::tracker_api::WaitingRun {
                            item: item.clone(),
                            url: url.to_owned(),
                        })
                        .collect(),
                    release: it.release.clone(),
                    awaits_release: i.state.awaits_release(item),
                    merged_at_ms: it.lane_at_merge.as_ref().map(|o| o.at_ms),
                    deploys: it
                        .deploys
                        .iter()
                        .map(|d| crate::tracker_api::RootDeploy {
                            env: d.env.clone(),
                            sha: d.sha.clone(),
                            rolled_back: d.rolled_back.as_ref().map(|r| serde_json::json!(r)),
                        })
                        .collect(),
                    reverted: it.reverted.is_some(),
                    auto_merge: match &i.forced_merge {
                        Some((id, due)) if id == item => Some(due.clone()),
                        _ => i.state.auto_merge_ready(item).map(|(pr, head, started)| {
                            crate::tracker_api::RootAutoMerge { pr, head, started }
                        }),
                    },
                }
            })
            .collect()
    }

    fn prerequisite_list(&self) -> Vec<Prerequisite> {
        let i = self.0.lock().unwrap();
        let entry = Key::new("prerequisite").unwrap();
        i.state
            .unopened_prerequisites()
            .into_iter()
            .map(|(it, needed_by)| {
                let target = it.target.clone().unwrap();
                let why = it.context.get(&entry).and_then(|at| {
                    match &i.log.get(*at as usize)?.1.record {
                        WorkRecord::Prerequisite { new: Some(n), .. } => match &n.why {
                            kbl_core::content::Content::Text(t) => Some(t.clone()),
                            _ => None,
                        },
                        _ => None,
                    }
                });
                Prerequisite {
                    item: it.id.clone(),
                    title: it.title.clone(),
                    source: target.source,
                    repo: target.repo,
                    why,
                    needed_by: needed_by.map(str::to_owned),
                }
            })
            .collect()
    }
}

impl Fake {
    /// The spec copy stored under `digest`.
    pub(crate) fn spec(&self, digest: &str) -> Option<String> {
        self.0.lock().unwrap().specs.get(digest).cloned()
    }

    /// The doc copy stored under `digest`.
    pub(crate) fn doc_copy(&self, digest: &str) -> Option<String> {
        self.0.lock().unwrap().docs.get(digest).cloned()
    }
}

impl Tracker for Fake {
    async fn features(&self, query: &FeatureQuery<'_>) -> Result<Vec<UpFeature>> {
        let i = self.0.lock().unwrap();
        let mut ids: Vec<&ItemId> = i.state.features.keys().collect();
        ids.sort();
        // Past `after` first, then wrapped around to the start.
        let split = query
            .after
            .map_or(0, |a| ids.partition_point(|id| id.as_str() <= a));
        ids.rotate_left(split);
        Ok(ids
            .into_iter()
            .filter_map(|id| {
                let f = &i.state.features[id];
                let t = i.state.items.get(id)?.target.as_ref()?;
                if f.closed.is_some() || t.source != query.source || !query.repos.contains(&t.repo)
                {
                    return None;
                }
                let mut unfetched: Vec<String> = Vec::new();
                for c in f.published.iter().rev().filter(|c| c.digest.is_none()) {
                    if !unfetched.contains(&c.commit) {
                        unfetched.push(c.commit.clone());
                    }
                }
                unfetched.truncate(3);
                Some(UpFeature {
                    item: id.clone(),
                    source: t.source.clone(),
                    repo: t.repo.clone(),
                    upstream: f.upstream.clone(),
                    spec: f.spec.as_ref().map(|l| UpSpec {
                        repo: l.repo.clone(),
                        path: l.path.clone(),
                    }),
                    unfetched,
                    docs: f
                        .docs
                        .docs
                        .iter()
                        .map(|(a, d)| UpDoc {
                            a: *a,
                            kind: d.kind,
                            repo: d.repo.clone(),
                            path: d.path.clone(),
                            // As the tracker lists it: after format 43 a read from before says nothing
                            // about proofs, so it is read again.
                            read_commit: d
                                .read
                                .as_ref()
                                .filter(|r| {
                                    r.gated || i.state.format() < kbl_core::work::FORMAT_V43
                                })
                                .map(|r| r.commit.clone()),
                            error_commit: d
                                .read_error
                                .as_ref()
                                .filter(|_| d.read_failing())
                                .and_then(|e| e.commit.clone()),
                            pr: d
                                .pr
                                .as_ref()
                                .filter(|p| {
                                    i.state.format() >= kbl_core::work::FORMAT_V42 && p.open()
                                })
                                .map(|p| crate::tracker_api::UpDocPr {
                                    url: p.pr.clone(),
                                    phase: p.phase,
                                }),
                        })
                        .collect(),
                    proposals: f
                        .proposals
                        .iter()
                        .filter_map(|q| match &q.source {
                            Some(kbl_core::work::Source::Upstream {
                                comment, digest, ..
                            }) => Some(UpProposal {
                                p: q.p,
                                comment: comment.clone(),
                                digest: digest.clone(),
                                open: q.state == kbl_core::work_fold::ProposalState::Open,
                                change: q.source_change.clone(),
                            }),
                            _ => None,
                        })
                        .collect(),
                    decided: f.decides.iter().map(|d| d.comment.clone()).collect(),
                    pending_logins: i
                        .state
                        .login_challenges
                        .iter()
                        .filter(|c| c.source == t.source)
                        .map(|c| c.login.clone())
                        .collect(),
                    mapped_users: i
                        .state
                        .logins
                        .iter()
                        .filter(|m| m.source == t.source && !i.hide_mappings)
                        .map(|m| m.user_id)
                        .collect(),
                    commands_through: f.commands_through,
                    code: i.state.code_work(id),
                    writebacks: f
                        .writebacks
                        .iter()
                        .filter(|w| w.state == kbl_core::work_fold::WriteBackState::Queued)
                        .filter_map(|w| {
                            let r = f.ruling(w.ruling)?;
                            Some(UpWriteBack {
                                ruling: r.n,
                                title: r.title.clone(),
                                text: r.text.clone(),
                                committer: r.by.to_string(),
                                supersedes: r.supersedes,
                            })
                        })
                        .take(5)
                        .collect(),
                })
            })
            .take(query.limit)
            .collect())
    }

    async fn decide(&self, r: &DecideRelay) -> Result<Relayed> {
        {
            let mut i = self.0.lock().unwrap();
            i.decides_sent += 1;
            if let Some(reply) = i.replies.pop_front() {
                return reply.map_err(|e| anyhow::anyhow!(e));
            }
        }
        let cmd = kbl_core::work_fold::DecideCmd {
            item: r.feature.clone(),
            comment: r.comment.clone(),
            user_id: r.user_id,
            login: r.login.to_ascii_lowercase(),
            p: r.proposal,
            digest: r.digest.clone(),
            created_ms: r.created_ms,
            edited: r.edited,
        };
        // The tracker's own steps: the verdict from the fold, the grant from
        // the org log, then the records in the order it writes them.
        let (verdict, records) = {
            let i = self.0.lock().unwrap();
            let verdict = i.state.decide_verdict(&cmd, self.now_locked(&i), |p| {
                i.deciders.contains(p.as_str())
            });
            let records = i.state.decide_records(&cmd, &verdict);
            (verdict, records)
        };
        let person = match &verdict {
            kbl_core::work_fold::Verdict::Commit { person } => Some(person.to_string()),
            _ => None,
        };
        for record in records {
            let (by, actor) = match (&record, &person) {
                (WorkRecord::DecideHandled { .. }, _) => ("ingest-gh".to_owned(), Actor::Tracker),
                (_, Some(p)) => (p.clone(), Actor::Person),
                _ => unreachable!("only a commit writes a ruling"),
            };
            self.push(&by, actor, record)
                .map_err(|why| anyhow::anyhow!("refused: {why}"))?;
        }
        use kbl_core::work_fold::Verdict;
        Ok(match verdict {
            Verdict::Commit { .. } => Relayed {
                outcome: "committed".into(),
                why: None,
            },
            Verdict::Refuse { why, .. } => Relayed {
                outcome: "refused".into(),
                why: serde_json::to_value(why)
                    .unwrap()
                    .as_str()
                    .map(str::to_owned),
            },
            Verdict::Seen => Relayed {
                outcome: "seen".into(),
                why: None,
            },
            Verdict::Full => Relayed {
                outcome: "full".into(),
                why: None,
            },
            Verdict::Closed => Relayed {
                outcome: "closed".into(),
                why: None,
            },
        })
    }

    async fn prove_login(&self, r: &ProofRelay) -> Result<Relayed> {
        self.0.lock().unwrap().decides_sent += 1;
        let who = {
            let i = self.0.lock().unwrap();
            i.state.prove_login(
                &r.source,
                r.user_id,
                &r.login.to_ascii_lowercase(),
                &r.code,
                r.created_ms,
                r.edited,
                self.now_locked(&i),
            )
        };
        let Some(person) = who else {
            return Ok(Relayed {
                outcome: "error".into(),
                why: Some("not_proven".into()),
            });
        };
        let record = WorkRecord::LoginMapped {
            source: r.source.clone(),
            user_id: r.user_id,
            login: r.login.to_ascii_lowercase(),
            person,
            proof: Some(r.comment.clone()),
        };
        self.push("ingest-gh", Actor::Tracker, record)
            .map_err(|why| anyhow::anyhow!("refused: {why}"))?;
        Ok(Relayed {
            outcome: "mapped".into(),
            why: None,
        })
    }

    async fn put_spec(&self, text: &str) -> Result<String> {
        let digest = kbl_core::artifact::ArtifactId::of(text.as_bytes())
            .as_str()
            .to_owned();
        self.0
            .lock()
            .unwrap()
            .specs
            .insert(digest.clone(), text.to_owned());
        Ok(digest)
    }

    async fn put_doc(&self, text: &str) -> Result<String> {
        let digest = kbl_core::artifact::ArtifactId::of(text.as_bytes())
            .as_str()
            .to_owned();
        // As the tracker does: only text a recorded read names.
        let named = self.0.lock().unwrap().state.features.values().any(|f| {
            f.docs
                .docs
                .values()
                .any(|d| d.read.as_ref().is_some_and(|r| r.digest == digest))
        });
        if !named {
            anyhow::bail!("could not store a doc copy: not_wanted");
        }
        self.0
            .lock()
            .unwrap()
            .docs
            .insert(digest.clone(), text.to_owned());
        Ok(digest)
    }

    async fn put_callgraph(
        &self,
        repo: &str,
        commit: &str,
        bytes: &[u8],
    ) -> Result<crate::tracker_api::GraphStored> {
        let _ = repo;
        // The tracker checks the file again, with the same function.
        let graph = kbl_core::callgraph::parse(bytes, Some(commit))
            .map_err(|c| anyhow::anyhow!("refused: {}", c.as_str()))?;
        let digest = kbl_core::artifact::ArtifactId::of(bytes)
            .as_str()
            .to_owned();
        self.0
            .lock()
            .unwrap()
            .graphs
            .insert(digest.clone(), (commit.to_owned(), bytes.to_vec()));
        Ok(crate::tracker_api::GraphStored {
            digest,
            symbols: graph.nodes.len() as u64,
            edges: graph.edges.len() as u64,
        })
    }

    async fn put_architecture(
        &self,
        repo: &str,
        commit: &str,
        files: &[(String, String)],
    ) -> Result<()> {
        self.0.lock().unwrap().architectures.push((
            repo.to_owned(),
            commit.to_owned(),
            files.to_vec(),
        ));
        Ok(())
    }

    async fn put_pr_architecture(
        &self,
        _repo: &str,
        pr: &str,
        head: &str,
        base: &str,
        files: &[(String, String)],
        base_files: Option<&[(String, String)]>,
    ) -> Result<Appended> {
        use kbl_core::architecture::{self, Architecture};
        let known = {
            let mut i = self.0.lock().unwrap();
            i.structures.push((
                pr.to_owned(),
                head.to_owned(),
                base.to_owned(),
                base_files.is_some(),
            ));
            i.known_bases.contains(base)
        };
        if base_files.is_none() && !known {
            return Ok(Appended::Refused("need_base".into()));
        }
        let parse = |f: &[(String, String)]| {
            if f.is_empty() {
                Architecture::default()
            } else {
                architecture::parse(f).0
            }
        };
        let old = base_files.map(parse).unwrap_or_default();
        let structure = architecture::structure(&old, &parse(files));
        let item = {
            let i = self.0.lock().unwrap();
            i.state
                .items
                .values()
                .find(|it| it.parent.is_none() && it.pr.as_deref() == Some(pr))
                .map(|it| it.id.clone())
        };
        let Some(item) = item else {
            return Ok(Appended::Refused("not_wanted".into()));
        };
        let record = WorkRecord::PrArchitecture {
            item,
            pr: pr.to_owned(),
            head: head.to_owned(),
            base: base.to_owned(),
            structure,
        };
        match self.push("tracker", Actor::Tracker, record) {
            Ok(()) => Ok(Appended::Written),
            Err(why) if why == "duplicate" => Ok(Appended::Written),
            Err(why) => Ok(Appended::Refused(why)),
        }
    }

    async fn put_slice(&self, bytes: &[u8]) -> Result<String> {
        kbl_core::callgraph::parse_slice(bytes).ok_or_else(|| anyhow::anyhow!("bad_slice"))?;
        let digest = kbl_core::artifact::ArtifactId::of(bytes)
            .as_str()
            .to_owned();
        self.0
            .lock()
            .unwrap()
            .slices
            .insert(digest.clone(), bytes.to_vec());
        Ok(digest)
    }

    async fn roots(&self) -> Result<Listed> {
        self.0.lock().unwrap().roots_calls += 1;
        Ok(Listed {
            roots: self.root_list(),
            prerequisites: self.prerequisite_list(),
            flakes: self
                .state()
                .flakes
                .iter()
                .map(|(name, f)| Flake {
                    flake: name.clone(),
                    check: f.check.clone(),
                    pattern: f.pattern.clone(),
                })
                .collect(),
        })
    }

    async fn append(&self, record: &WorkRecord) -> Result<Appended> {
        anyhow::ensure!(
            !self.0.lock().unwrap().append_fails,
            "the tracker is unreachable"
        );
        anyhow::ensure!(
            self.0.lock().unwrap().fail_kind != Some(record.kind()),
            "the tracker is unreachable"
        );
        if self.0.lock().unwrap().refuse_kind == Some(record.kind()) {
            return Ok(Appended::Refused("format".into()));
        }
        self.spend_write()?;
        // The tracker's ingest gate: ingest links and unlinks only edges its
        // own link made.
        if let WorkRecord::Linked { item, to } | WorkRecord::Unlinked { item, to } = record {
            let mut i = self.0.lock().unwrap();
            if matches!(record, WorkRecord::Linked { .. }) {
                i.links_sent += 1;
            }
            let edge = (item.clone(), to.clone());
            let ours = i.ingest_edges.contains(&edge);
            match (record, i.state.edges.contains(&edge)) {
                (WorkRecord::Linked { .. }, true) if !ours => {
                    return Ok(Appended::Refused("already_linked".into()));
                }
                (WorkRecord::Unlinked { .. }, false) => {
                    return Ok(Appended::Refused("not_linked".into()));
                }
                (WorkRecord::Unlinked { .. }, true) if !ours => {
                    return Ok(Appended::Refused("not_ingests".into()));
                }
                _ => {}
            }
        }
        // The tracker's gate for feature records: ingest writes an upstream
        // proposal and two records about what it read, and numbers the proposal.
        let mut record = record.clone();
        match &mut record {
            WorkRecord::RulingProposed {
                section: None,
                item,
                p,
                source,
                ..
            } => {
                if !matches!(source, Some(kbl_core::work::Source::Upstream { .. })) {
                    return Ok(Appended::Refused("not_allowed".into()));
                }
                let n = self
                    .0
                    .lock()
                    .unwrap()
                    .state
                    .features
                    .get(item)
                    .map_or(0, |f| f.proposals.len());
                *p = u32::try_from(n + 1).unwrap();
            }
            WorkRecord::SpecFetched { digest, .. }
                if !self.0.lock().unwrap().specs.contains_key(digest) =>
            {
                return Ok(Appended::Refused("no_such_copy".into()));
            }
            // As the tracker does: a read names a stored file and an analysis
            // a stored slice.
            WorkRecord::CodeIndexRead {
                digest: Some(d), ..
            } if !self.0.lock().unwrap().graphs.contains_key(d.as_str()) => {
                return Ok(Appended::Refused("no_such_index".into()));
            }
            WorkRecord::CodeAnalysisRead { slice, .. }
                if !self.0.lock().unwrap().slices.contains_key(slice.as_str()) =>
            {
                return Ok(Appended::Refused("no_such_slice".into()));
            }
            // As the tracker does: a read goes in as the log's format holds it.
            WorkRecord::DocRead {
                summary: Some(s), ..
            } => s.fit_to(self.0.lock().unwrap().state.format()),
            _ => {}
        }
        let pushed = self.push("ingest-gh", Actor::Tracker, record);
        if pushed.is_ok() && std::mem::take(&mut self.0.lock().unwrap().lose_next_append_reply) {
            anyhow::bail!("the reply was lost");
        }
        Ok(match pushed {
            Ok(()) => Appended::Written,
            Err(why) => {
                self.0.lock().unwrap().refused += 1;
                Appended::Refused(why)
            }
        })
    }

    async fn load(&self, _: &str) -> Result<Saved> {
        let i = self.0.lock().unwrap();
        Ok(match &i.saved {
            Some((v, ver)) => (Some(v.clone()), Some(*ver)),
            None => (None, None),
        })
    }

    async fn save(&self, _: &str, state: &Value, version: Option<u64>) -> Result<u64> {
        self.spend_write()?;
        let mut i = self.0.lock().unwrap();
        anyhow::ensure!(!i.save_fails, "the tracker refused the save");
        if let Some(left) = i.saves_left.as_mut() {
            anyhow::ensure!(*left > 0, "the tracker refused the save");
            *left -= 1;
        }
        if std::mem::take(&mut i.race_next_save) {
            let now = i.saved.as_ref().map_or(0, |(_, v)| *v);
            let other = i.saved.as_ref().map_or_else(
                || serde_json::to_value(crate::state::State::default()).unwrap(),
                |(s, _)| s.clone(),
            );
            i.saved = Some((other, now + 1));
        }
        let now = i.saved.as_ref().map(|(_, v)| *v);
        anyhow::ensure!(now == version, "stale_state");
        let next = now.unwrap_or(0) + 1;
        i.saved = Some((state.clone(), next));
        Ok(next)
    }
}
