//! The app's state and the one task that feeds it: the log, followed from a gateway, or the
//! built-in fixture. Components read the signals here and nothing else.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use dioxus::prelude::*;

use crate::board::{Board, Snapshot};
use crate::follow::{
    Backoff, DEFAULT_GATEWAY, Follow, GatewayMessage, Joined, gateway_host, join, join_fatal,
};
use crate::logic::activity::Activities;
use crate::logic::inbox::{InboxKind, Waiting, track_waiting};
use crate::logic::moving::Eligibility;
use crate::logic::signin::{Offer, Signed, renew_in, take_error, team_problem};
use crate::logic::views::{
    SavedView, View, ViewSpec, decode_item, decode_spec, decode_view, encode_item, encode_spec,
    parse_query, parse_saved, write_query,
};
use crate::logic::writes::{
    Job, Write, WriteArgs, WriteKind, WriteStatus, Writes, already_answered, can, can_assign,
    can_set_needs, can_undo, jobs_for, marks_after, put_write, redo_stale, undo_request,
    unflag_returns_wait,
};
use crate::net::{self, Incoming};
use crate::session::{self, GatewaySession, Pick};
use crate::tracker::{self, Outcome, Refresh, TokenSource, Tracker};

/// Where the log stands.
#[derive(Clone, Debug, PartialEq)]
pub enum Conn {
    /// The link named no gateway session.
    Setup,
    /// No view link and nobody signed in, where the tracker offers single sign-on.
    SignIn,
    /// The link named a gateway the app will not send a token to.
    Refused(String),
    /// Reading the log; `records` have reached the fold.
    Loading {
        records: u64,
    },
    Live,
    /// Lost the connection; trying again in `secs`.
    Retrying {
        secs: u32,
        why: String,
    },
    /// A stop a retry cannot fix: what happened, and the gateway's or the reader's code for it
    /// (empty when there is none).
    Stopped {
        why: String,
        code: String,
    },
    /// The built-in log, read at a pinned time.
    #[cfg_attr(not(feature = "fixture"), allow(dead_code))]
    Fixture,
}

/// Everything the page draws from. All fields are signals, so the struct is `Copy`.
#[derive(Clone, Copy)]
pub struct Store {
    /// What the views read: the log's snapshot, with its items and Blocked rows scoped to the
    /// project the page shows.
    pub snap: Signal<Option<Rc<Snapshot>>>,
    /// The same snapshot before the scope, so a switch scopes again without waiting for the log
    /// and the project list names every project.
    pub everything: Signal<Option<Rc<Snapshot>>>,
    /// The project whose work the page shows (`github:getfelix/kbl`, or `unassigned`); None is
    /// every project. Part of the address, and never of a saved view, so opening one cannot
    /// widen or move the scope.
    pub project: Signal<Option<String>>,
    pub conn: Signal<Conn>,
    /// The page's clock, moved on every 30 s so ages stay true without a new record.
    pub now: Signal<f64>,
    pub view: Signal<View>,
    /// Light or dark, from the link or the system, switched from the palette for the run.
    pub theme: Signal<crate::logic::theme::Theme>,
    pub accent: Signal<crate::logic::theme::Accent>,
    /// Compact density: tighter rows and cards. Kept in this browser, as the TypeScript page did.
    pub compact: Signal<bool>,
    /// The gateway's host, shown beside the connection state.
    pub host: Signal<String>,
    /// The room whose log the page follows, for keys kept per room.
    pub room: Signal<String>,
    /// The viewer's "since you were last here" mark, under the key it was read for.
    pub seen: Signal<Option<(String, crate::logic::seen::Mark)>>,
    pub waiting: Signal<BTreeMap<String, Waiting>>,
    /// Who is signed in to the tracker. The token itself is never in a signal.
    pub auth: Signal<Auth>,
    /// The tracker as the signed-in person, for its /v1 routes.
    pub tracker: Signal<Option<Tracker>>,
    /// The signed-in person's teams and whether they are an org admin, from `/v1/me`, for the
    /// Sources page's calls. Empty while signed out.
    pub teams: Signal<Vec<String>>,
    pub org_admin: Signal<bool>,
    /// The review limit the tracker reported for the team, 0 for none: at it, agents pause.
    pub review_limit: Signal<u32>,
    /// What the tracker offers for single sign-on: the web, desktop and phone builds, None without
    /// it.
    pub offer: Signal<Option<Offer>>,
    /// A failed sign-in's sentence, from the address the tracker sent the person back to.
    pub sign_in_error: Signal<Option<&'static str>>,
    pub sign_in_open: Signal<bool>,
    /// The desktop or phone app waits for the system browser to finish a sign-on.
    pub sign_in_waiting: Signal<bool>,
    /// The tracker's answer to why each agent gets no work, for Home's chain.
    pub eligibility: Signal<Option<Eligibility>>,
    /// What the list shows: layout, search, filters and grouping, as the address has them.
    pub spec: Signal<ViewSpec>,
    /// The row or card the keys act on.
    pub selected: Signal<Option<String>>,
    /// Roots whose sub-task list is open.
    pub expanded: Signal<Vec<String>>,
    /// Folded groups and lanes, by `collapse_key`.
    pub collapsed: Signal<Vec<String>>,
    /// Every item a card of its own, rather than sub-tasks under their root.
    pub child_cards: Signal<bool>,
    pub saved: Signal<Vec<SavedView>>,
    /// The palette, the shortcuts or the saved-view dialog, over the page.
    pub overlay: Signal<Overlay>,
    /// A text field or select has the focus, so letter keys type rather than act.
    pub typing: Signal<bool>,
    /// The keys moved the selection, so the selected row takes the focus.
    pub focus_rows: Signal<bool>,
    /// The item the side panel shows, as the address has it.
    pub open: Signal<Option<String>>,
    /// What happened on the open item and its children, read when it opens or the log moves.
    pub activity: Signal<Rc<Activities>>,
    /// The fold the source applies records to, for what a snapshot does not carry.
    fold: Signal<Option<Rc<RefCell<Board>>>>,
    /// The writes this page sent, newest batches kept.
    pub writes: Signal<Writes>,
    /// The last batch and write numbers handed out.
    write_seq: Signal<(u64, u64)>,
    /// The batch whose activity line the person dismissed.
    pub dismissed: Signal<Option<u64>>,
    /// The write dialog over the page, if any.
    pub dialog: Signal<WriteDialog>,
    /// The items marked for a bulk action, in the order they were marked.
    pub marked: Signal<Vec<String>>,
    /// What leaving the open editor would cost, which a way out asks about first.
    pub unsaved: Signal<Unsaved>,
    /// The question a way out of the editor is waiting on.
    pub leave: Signal<Option<LeaveAsk>>,
    /// The kind Needs you shows, or None for every kind. Not part of the address.
    pub kind: Signal<Option<InboxKind>>,
    /// The feature whose page the Features view shows, as the address has it.
    pub feature: Signal<Option<String>>,
    /// What the tracker says the signed-in person may do on that page.
    pub viewer_read: Signal<ViewerRead>,
    /// The tracker's read of that feature's artifacts, for the Artifacts tab.
    pub docs_read: Signal<DocsRead>,
    /// The feature and artifact open in the editor on the Artifacts tab, if any.
    pub editing: Signal<Option<(String, u32)>>,
    /// An editor command from the palette, which the open editor runs and clears.
    pub editor_command: Signal<Option<&'static str>>,
    /// A feature page command from a key or the palette (`commit`, `publish`, `propose`,
    /// `comment`), which the open feature page runs and clears.
    pub feature_command: Signal<Option<&'static str>>,
    /// What the command palette opens with typed in, such as "Go to feature".
    pub palette_query: Signal<String>,
    /// The proposal whose Accept was opened from the spec margin to write it into the text:
    /// (feature, proposal).
    pub write_here: Signal<Option<(String, u32)>>,
    /// A decision just committed from such an Accept, for the open spec editor to write in.
    pub written: Signal<Option<Written>>,
    /// The features the tracker says the signed-in person may decide, for Home's lights.
    pub mine: Signal<MineRead>,
    /// The feature dialog over the page, if any.
    pub feature_dialog: Signal<FeatureDialog>,
    /// Whether the signed-in person may create a feature, as last read from `features/mine`.
    pub create_right: Signal<Option<crate::logic::feature_forms::RightState>>,
    /// What the last feature write did, for the page it lands on: a create opens the new
    /// feature's page, which says so.
    pub feature_said: Signal<String>,
    /// The feature page's tab, and the graph tab's form, filters and selection, as the address
    /// has them.
    pub graph: Signal<crate::logic::feature_graph::GraphView>,
    /// The work map's form, filters and selection, as the address has them.
    pub map: Signal<crate::logic::work_map::MapView>,
    /// Where the architecture map is, as the address has it.
    pub arch: Signal<crate::logic::arch::ArchView>,
}

/// A feature page's dialog: the commit panel, publishing a spec commit, or a reason for
/// reject, close and reopen. Numbers name the decision or proposal it is about.
#[derive(Clone, Debug, PartialEq)]
pub enum FeatureDialog {
    None,
    Panel {
        mode: crate::logic::features::PanelMode,
        ruling: Option<u32>,
        proposal: Option<u32>,
    },
    Publish,
    Reason {
        kind: crate::logic::features::ReasonKind,
        proposal: Option<u32>,
    },
    /// New feature, from the list. `key` names this opening's request across retries.
    Create {
        key: String,
    },
    /// Link spec, Change owner or Raise budget.
    Edit(EditKind),
}

/// A decision committed from a proposal's "Accept and write it here": its number, the
/// section the proposal named, and the text to write under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Written {
    pub feature: String,
    pub ruling: u32,
    pub section: Option<String>,
    pub text: String,
}

/// The three small forms on a feature page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditKind {
    LinkSpec,
    Owner,
    Budget,
}

/// The tracker's page read for one feature, under the key it was asked for: the person and
/// what the permissions depend on in the log (`viewer_stamp`). A record that changes the owner
/// or closes the feature changes the key, and the page asks again.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum ViewerRead {
    #[default]
    None,
    Checking(String),
    Read(String, crate::logic::features::TrackerPage),
    Failed(String, String),
}

/// The Artifacts tab's read, under the key it was asked for (`person|feature`) and the page's
/// own view of the link queue when it was asked, so a new proposal reads it again.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DocsRead {
    pub key: String,
    pub stamp: String,
    pub checking: bool,
    pub page: Option<crate::logic::feature_docs::DocsPage>,
    pub problem: Option<String>,
}

impl ViewerRead {
    pub fn key(&self) -> Option<&str> {
        match self {
            ViewerRead::None => None,
            ViewerRead::Checking(k) | ViewerRead::Read(k, _) | ViewerRead::Failed(k, _) => Some(k),
        }
    }
}

/// The tracker's `features/mine` answer, under the key it was asked for.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct MineRead {
    pub key: String,
    pub ids: Vec<String>,
    pub truncated: bool,
    pub problem: Option<String>,
    pub answered: bool,
}

/// A write that asks before it is sent, or needs more than one press.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum WriteDialog {
    #[default]
    None,
    Confirm(ConfirmKind, Vec<String>),
    Block(String),
    /// The assign picker; the team's agents fill in when the tracker answers.
    Assign {
        item: String,
        agents: Option<Vec<String>>,
    },
    Needs(String),
    /// The redo confirm, from the picked decision or the newest one.
    Redo {
        item: String,
        pick: Option<f64>,
    },
}

/// The writes that ask to confirm first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfirmKind {
    Accept,
    Reject,
    Close,
    Unflag,
}

impl ConfirmKind {
    pub fn kind(self) -> WriteKind {
        match self {
            ConfirmKind::Accept => WriteKind::Accept,
            ConfirmKind::Reject => WriteKind::Reject,
            ConfirmKind::Close => WriteKind::Close,
            ConfirmKind::Unflag => WriteKind::Unflag,
        }
    }
}

/// What sits over the page, one at a time.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Overlay {
    #[default]
    None,
    Palette,
    Help,
    /// Naming a new view (None) or editing a saved one.
    SaveView(Option<String>),
    /// Queue triage for existing issues, for the shown project.
    QueueTriage,
    /// Stopping a repo's line.
    StopLine,
}

/// Where this browser keeps saved views and the child-cards choice: the same keys as the
/// TypeScript page, so both read the same views.
pub const VIEWS_KEY: &str = "kbl.dashboard.views";
pub const CHILDREN_KEY: &str = "kbl.dashboard.children";
pub const DENSITY_KEY: &str = "kbl.dashboard.density";
pub const ACCENT_KEY: &str = "kbl.dashboard.accent";

/// Where the viewer stands with the tracker.
#[derive(Clone, Debug, PartialEq)]
pub enum Auth {
    SignedOut,
    Checking,
    SignedIn {
        person: String,
        email: String,
    },
    /// The tracker would not take the token, or the person is in the wrong team.
    Refused(String),
}

/// What leaving the open editor would cost: nothing, changes kept as a draft, or changes too
/// large to keep, which leaving loses.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Unsaved {
    #[default]
    None,
    Kept,
    Lost,
}

/// The question before leaving the editor, and what Leave goes on to do.
#[derive(Clone)]
pub struct LeaveAsk {
    pub why: &'static str,
    pub go: Rc<dyn Fn()>,
}

thread_local! {
    /// The editor's text would be lost by leaving the page: what the browser's own warning reads.
    static LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The editor says what leaving would cost, as its text and draft change.
pub fn set_unsaved(mut store: Store, u: Unsaved) {
    if *store.unsaved.peek() != u {
        store.unsaved.set(u);
    }
    LOST.with(|l| l.set(u == Unsaved::Lost));
}

/// Leaving the page now would lose the editor's text.
#[cfg_attr(not(feature = "web"), allow(dead_code))]
pub fn unsaved_lost() -> bool {
    LOST.with(std::cell::Cell::get)
}

const LEAVE_LOSES: &str = "These changes are too large to keep as a draft, so leaving loses them. Any earlier draft of this artifact stays.";
const SIGN_OUT_DROPS: &str = "Signing out removes the drafts kept in this browser, these changes with them. They are not in the repo.";

/// Runs `go` now, or asks first when it would lose the editor's changes: any way out when they
/// are too large to keep, and sign-out, which removes kept drafts too. A kept draft comes back
/// when the artifact opens again, so leaving it needs no question.
pub fn leave_then(mut store: Store, signing_out: bool, go: impl Fn() + 'static) {
    let why = match (*store.unsaved.peek(), signing_out) {
        (Unsaved::Lost, _) => Some(LEAVE_LOSES),
        (Unsaved::Kept, true) => Some(SIGN_OUT_DROPS),
        _ => None,
    };
    match why {
        None => go(),
        Some(why) => store.leave.set(Some(LeaveAsk {
            why,
            go: Rc::new(go),
        })),
    }
}

impl Store {
    pub fn new() -> Self {
        let search = net::opened_with();
        Store {
            snap: Signal::new(None),
            everything: Signal::new(None),
            project: Signal::new(crate::logic::projects::project_from_search(&search)),
            conn: Signal::new(Conn::Setup),
            now: Signal::new(net::now_ms()),
            view: Signal::new(decode_view(&search)),
            theme: Signal::new(crate::logic::theme::first_theme(&search, false)),
            accent: Signal::new(crate::logic::theme::first_accent(
                &search,
                net::local_get(ACCENT_KEY).as_deref(),
            )),
            host: Signal::new(String::new()),
            room: Signal::new(String::new()),
            seen: Signal::new(None),
            waiting: Signal::new(BTreeMap::new()),
            auth: Signal::new(Auth::SignedOut),
            tracker: Signal::new(None),
            teams: Signal::new(Vec::new()),
            org_admin: Signal::new(false),
            review_limit: Signal::new(0),
            offer: Signal::new(None),
            sign_in_error: Signal::new(None),
            sign_in_open: Signal::new(false),
            sign_in_waiting: Signal::new(false),
            eligibility: Signal::new(None),
            spec: Signal::new(decode_spec(&search)),
            selected: Signal::new(decode_item(&search)),
            expanded: Signal::new(Vec::new()),
            collapsed: Signal::new(Vec::new()),
            child_cards: Signal::new(net::local_get(CHILDREN_KEY).as_deref() == Some("cards")),
            compact: Signal::new(net::local_get(DENSITY_KEY).as_deref() == Some("compact")),
            saved: Signal::new(parse_saved(net::local_get(VIEWS_KEY).as_deref())),
            overlay: Signal::new(Overlay::None),
            typing: Signal::new(false),
            focus_rows: Signal::new(false),
            open: Signal::new(decode_item(&search)),
            feature: Signal::new(crate::logic::views::decode_feature(&search)),
            viewer_read: Signal::new(ViewerRead::None),
            docs_read: Signal::new(DocsRead::default()),
            editing: Signal::new(None),
            editor_command: Signal::new(None),
            feature_command: Signal::new(None),
            palette_query: Signal::new(String::new()),
            write_here: Signal::new(None),
            written: Signal::new(None),
            mine: Signal::new(MineRead::default()),
            feature_dialog: Signal::new(FeatureDialog::None),
            create_right: Signal::new(None),
            feature_said: Signal::new(String::new()),
            graph: Signal::new(crate::logic::feature_graph::decode_graph(&search)),
            map: Signal::new(crate::logic::work_map::decode_map(&search)),
            arch: Signal::new(crate::logic::arch::decode_arch(&search)),
            activity: Signal::new(Rc::new(Activities::new())),
            fold: Signal::new(None),
            writes: Signal::new(Writes::default()),
            write_seq: Signal::new((0, 0)),
            dismissed: Signal::new(None),
            dialog: Signal::new(WriteDialog::None),
            marked: Signal::new(Vec::new()),
            kind: Signal::new(None),
            unsaved: Signal::new(Unsaved::None),
            leave: Signal::new(None),
        }
    }

    fn publish(mut self, board: &Board, now: f64) {
        let all = Rc::new(board.snapshot(now));
        let at = all.head.map_or(0.0, |h| h as f64);
        // Waits are tracked on every project's items, so a switch of scope keeps them.
        let next = track_waiting(&self.waiting.peek(), &all.items, at);
        self.waiting.set(next);
        let snap = scope_snapshot(&all, self.project.peek().as_deref());
        // A mark on an item the log no longer has, or that is outside the project, would act on
        // nothing.
        let kept: Vec<String> = self
            .marked
            .peek()
            .iter()
            .filter(|id| snap.items.iter().any(|i| &i.id == *id))
            .cloned()
            .collect();
        if kept.len() != self.marked.peek().len() {
            self.marked.set(kept);
        }
        self.everything.set(Some(all));
        self.snap.set(Some(snap));
        read_activity(self, board);
        settle(self);
    }

    /// Hands the store the fold a source applies to, so the panel can read from it.
    fn hold(mut self, board: &Rc<RefCell<Board>>) {
        self.fold.set(Some(board.clone()));
    }
}

/// The snapshot with its items and Blocked rows in `project`, or the same one for every project.
fn scope_snapshot(all: &Rc<Snapshot>, project: Option<&str>) -> Rc<Snapshot> {
    use crate::logic::projects::{scope_blocked, scope_items};
    let Some(p) = project else {
        return all.clone();
    };
    let items = scope_items(&all.items, Some(p));
    let blocked = scope_blocked(&all.blocked, &items);
    let features = crate::logic::projects::scope_features(&all.features, Some(p));
    Rc::new(Snapshot {
        items,
        blocked,
        feature_count: features.len() as u32,
        features,
        ..(**all).clone()
    })
}

/// Shows one project's work, or every project's with None. Marks and the open item belong to
/// the project that was shown, so a bulk action or the panel can never act on another
/// project's work; filters, search and the view stay. The switch makes a history entry, so
/// Back shows the project that was shown before.
pub fn show_project(store: Store, project: Option<String>) {
    if *store.project.peek() == project {
        return;
    }
    let search = encode_item(&net::current_search(), *store.view.peek(), None);
    let search = crate::logic::projects::project_to_search(&search, project.as_deref());
    scope_to(store, project);
    net::set_address(&search, true);
}

fn scope_to(mut store: Store, project: Option<String>) {
    store.project.set(project.clone());
    let all = store.everything.peek().clone();
    if let Some(all) = all {
        store
            .snap
            .set(Some(scope_snapshot(&all, project.as_deref())));
    }
    store.marked.set(Vec::new());
    store.selected.set(None);
    if store.open.peek().is_some() {
        store.open.set(None);
        refresh_activity(store);
    }
}

/// The projects the log has work in, and whether the page can show the one it is scoped to.
pub fn projects(store: Store) -> (Vec<crate::logic::projects::ProjectEntry>, bool) {
    use crate::logic::projects::{project_known, project_list};
    let all = store.everything.read();
    let items = all.as_ref().map_or(&[][..], |s| &s.items[..]);
    let synced = all.is_some() && !matches!(*store.conn.read(), Conn::Loading { .. });
    let known = project_known(items, store.project.read().as_deref(), synced);
    (project_list(items), known)
}

/// Reads what happened on the open item and its children, which the panel's sections show.
fn read_activity(mut store: Store, board: &Board) {
    let open = store.open.peek().clone();
    let next: Activities = match open {
        None => Activities::new(),
        Some(id) => {
            let snap = store.snap.peek();
            let kids = snap
                .as_ref()
                .map(|s| {
                    s.items
                        .iter()
                        .filter(|i| i.parent.as_deref() == Some(id.as_str()))
                        .map(|i| i.id.clone())
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default();
            std::iter::once(id)
                .chain(kids)
                .map(|i| {
                    let ev = board.activity(&i);
                    (i, ev)
                })
                .collect()
        }
    };
    if **store.activity.peek() != next {
        store.activity.set(Rc::new(next));
    }
}

/// Opens `id` in the side panel, or closes the panel for None, and keeps it in the address.
/// Opening from a closed panel makes a history entry, so Back closes it again.
pub fn open_item(mut store: Store, id: Option<String>) {
    let was = store.open.peek().clone();
    if was == id {
        return;
    }
    let search = encode_item(&net::current_search(), *store.view.peek(), id.as_deref());
    if let Some(id) = &id {
        // The selection goes to the row that shows the item: the item, or the nearest shown
        // root of a child the list folds away.
        let at = {
            let snap = store.snap.peek();
            snap.as_ref().map(|s| {
                let look = Look::peek(store);
                let shown = shown(s, &look);
                crate::logic::list::selection_for(&shown, id)
            })
        };
        store.selected.set(Some(at.unwrap_or_else(|| id.clone())));
    }
    store.open.set(id);
    net::set_address(&search, was.is_none());
    refresh_activity(store);
}

/// The Metrics page's report for the last `days`, folded from the log the source holds.
/// Reading the snapshot and the clock ties the page to new records and to the time.
pub fn metrics(store: Store, days: u32) -> Option<crate::logic::numbers::MetricsReport> {
    let _ = store.snap.read();
    let now = *store.now.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().metrics(now, days)
}

/// The factory scorecard over the last `days`, from the fold, read as [`metrics`] is.
pub fn scorecard(store: Store, days: u32) -> Option<crate::logic::scorecard::Scorecard> {
    let _ = store.snap.read();
    let now = *store.now.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().scorecard(now, days)
}

/// What claims cost and every price set, from the fold. Reading the snapshot ties the page to
/// new records.
pub fn spend(store: Store) -> Option<crate::logic::spend::Spend> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().spend()
}

/// The spend as the fold has it now, without tying the caller to new records: for a form that
/// checks, at the moment it acts, what a change would replace.
pub fn spend_now(store: Store) -> Option<crate::logic::spend::Spend> {
    let fold = store.fold.peek().clone()?;
    fold.borrow().spend()
}

/// Sends a price typed in dollars, from an optional UTC day. `replaced` is the price the person
/// saw (None when none): the tracker refuses if that is no longer what is in effect. Resolves to
/// why it was refused, or None once written.
pub async fn set_price(
    store: Store,
    model: String,
    unit: crate::logic::spend::PriceUnit,
    text: String,
    from: String,
    replaced: Option<crate::logic::spend::PriceEntry>,
) -> Option<String> {
    let now = *store.now.peek();
    let req = match crate::logic::spend::price_request(
        &model,
        unit,
        &text,
        &from,
        now,
        replaced.as_ref(),
    ) {
        Ok(r) => r,
        Err(why) => return Some(why),
    };
    let Some(tracker) = store.tracker.peek().clone() else {
        return Some("Not signed in to the tracker.".into());
    };
    match tracker.write(&req).await {
        Outcome::Ok { .. } => None,
        Outcome::Refused { why, .. } if why == "price_changed" => {
            Some("Price changed, review and retry.".into())
        }
        o => Some(o.reason()),
    }
}

/// The tracker refused a write because the token no longer works: drop it, so the page asks the
/// person to sign in again. Only when the tracker that answered is still the one in use.
fn signed_out_by(mut store: Store, t: &Tracker, o: &Outcome) {
    if let Outcome::Refused {
        signed_out: true,
        reason,
        ..
    } = o
        && store.tracker.peek().as_ref() == Some(t)
    {
        session::forget_person();
        store.tracker.set(None);
        store.auth.set(Auth::Refused(reason.clone()));
    }
}

/// Stops each named worker in turn. A worker the tracker says is already stopped (`bad_worker`)
/// is where the person wanted it, so it is not a failure. Resolves to why the first other
/// refusal happened, or None once all stopped.
pub async fn stop_workers(store: Store, names: Vec<String>) -> Option<String> {
    for name in names {
        let Some(t) = store.tracker.peek().clone() else {
            return Some(format!("{name}: Not signed in to the tracker."));
        };
        let o = t.write(&crate::logic::workers::stop_request(&name)).await;
        signed_out_by(store, &t, &o);
        match o {
            Outcome::Ok { .. } => {}
            Outcome::Refused { ref why, .. } if why == "bad_worker" => {}
            o => return Some(format!("{name}: {}", o.reason())),
        }
    }
    None
}

/// Records a request for `count` workers from `supervisor`. Resolves to None once recorded, or
/// to the tracker's code and why not.
pub async fn request_pool(
    store: Store,
    supervisor: String,
    count: u32,
) -> Option<(String, String)> {
    let Some(t) = store.tracker.peek().clone() else {
        return Some(("signed_out".into(), "Not signed in to the tracker.".into()));
    };
    let id = crate::logic::pools::new_request_id(net::now_ms(), net::random());
    // With no project shown, a request names none and the supervisor uses its own binding.
    let project = store.project.peek().clone();
    let req = crate::logic::pools::pool_request(&id, &supervisor, count, project.as_deref());
    let o = t.write(&req).await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => None,
        Outcome::Refused { why, reason, .. } => Some((why, reason)),
        o => Some(("failed".into(), o.reason())),
    }
}

/// The issues of the shown project that wait for a person with no agent work, for Queue
/// triage, or why the page cannot say.
pub async fn admission_preview(store: Store) -> Result<crate::logic::admission::Waiting, String> {
    let project = store.project.peek().clone();
    admission_preview_in(store, project).await
}

/// The same for `project`, a page key such as `github:getfelix/kbl`.
pub async fn admission_preview_in(
    store: Store,
    project: Option<String>,
) -> Result<crate::logic::admission::Waiting, String> {
    use crate::logic::admission::{admission_body, admission_refusal, parse_waiting};
    let Some(t) = store.tracker.peek().clone() else {
        return Err("Not signed in to the tracker.".into());
    };
    let Some(body) = admission_body(project.as_deref(), None) else {
        return Err("Choose a project first: triage is queued for one project at a time.".into());
    };
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        return Ok(fixture_waiting(
            store,
            project.as_deref().unwrap_or_default(),
        ));
    }
    let (o, b) = t
        .post_read(
            "/v1/work/admission/preview",
            body,
            "No answer from the tracker.",
        )
        .await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => {
            parse_waiting(&b).ok_or_else(|| "The tracker answered without a list.".into())
        }
        Outcome::Refused { why, reason, .. } => Err(admission_refusal(why == "404", &reason)),
        o => Err(o.reason()),
    }
}

/// Queues triage for `items` of the shown project: what was created, skipped and failed, or
/// why nothing was sent.
pub async fn admission_backfill(
    store: Store,
    items: Vec<String>,
) -> Result<crate::logic::admission::Backfill, String> {
    let project = store.project.peek().clone();
    admission_backfill_in(store, project, items).await
}

/// Queues triage for `items` of `project`, a page key such as `github:getfelix/kbl`.
pub async fn admission_backfill_in(
    store: Store,
    project: Option<String>,
    items: Vec<String>,
) -> Result<crate::logic::admission::Backfill, String> {
    use crate::logic::admission::{admission_body, admission_refusal, parse_backfill};
    let Some(t) = store.tracker.peek().clone() else {
        return Err("Not signed in to the tracker.".into());
    };
    let Some(body) = admission_body(project.as_deref(), Some(&items)) else {
        return Err(
            "These issues belong to no project, so triage cannot be queued for them.".into(),
        );
    };
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        return Err("The built-in log has no tracker, so nothing was sent.".into());
    }
    // The tracker may have queued some before the page stopped waiting; a retry creates
    // nothing twice.
    let (o, b) = t
        .post_read(
            "/v1/work/admission/backfill",
            body,
            "No answer from the tracker; some may have been queued. Run it again: nothing is queued twice.",
        )
        .await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => {
            parse_backfill(&b).ok_or_else(|| "The tracker answered without a result.".into())
        }
        Outcome::Refused { why, reason, .. } => Err(admission_refusal(why == "404", &reason)),
        o => Err(o.reason()),
    }
}

/// Queues triage for a Triage selection, one call per project, and says what it did in a line:
/// queued, then each reason for the rest. Roots an outside author opened are refused by the
/// tracker for agents and reported, never queued.
pub async fn queue_triage_for(store: Store, rows: Vec<(String, Option<String>)>) -> String {
    use crate::logic::admission::{Backfill, bulk_line};
    let (calls, no_project) = crate::logic::first_import::backfill_calls(&rows);
    let mut done = Backfill::default();
    let mut refused = Vec::new();
    for (project, ids) in calls {
        match admission_backfill_in(store, Some(project), ids).await {
            Ok(b) => done.merge(b),
            Err(why) => refused.push(why),
        }
    }
    bulk_line(&done, no_project, &refused)
}

/// Queues triage for everything waiting in `project`, in rounds: each queues the preview's
/// first 200 roots, then the preview is read again, until nothing waits, a round queues
/// nothing, or `MAX_ROUNDS` rounds are done. `progress` gets a line after each round.
pub async fn queue_waiting(
    store: Store,
    project: String,
    first: crate::logic::admission::Waiting,
    mut progress: impl FnMut(String),
) -> String {
    use crate::logic::admission::{Backfill, bulk_line};
    let total = first.waiting;
    let mut done = Backfill::default();
    let mut refused = Vec::new();
    let mut now = first;
    for round in 1..=crate::logic::first_import::MAX_ROUNDS {
        let ids: Vec<String> = now.items.iter().map(|(i, _)| i.clone()).collect();
        if ids.is_empty() {
            break;
        }
        match admission_backfill_in(store, Some(project.clone()), ids).await {
            Ok(b) => {
                let made = b.created.len();
                done.merge(b);
                progress(format!(
                    "Queued {} of {total} (round {round})...",
                    done.created.len()
                ));
                if made == 0 {
                    break;
                }
            }
            Err(why) => {
                refused.push(why);
                break;
            }
        }
        if !now.more {
            break;
        }
        match admission_preview_in(store, Some(project.clone())).await {
            Ok(w) => now = w,
            Err(why) => {
                refused.push(why);
                break;
            }
        }
    }
    let mut line = bulk_line(&done, 0, &refused);
    if now.more && done.created.len() as u64 >= crate::logic::first_import::queue_plan(total).1 {
        line.push_str(" More still wait; run it again for the rest.");
    }
    line
}

/// The built-in log's answer to a preview: the project's roots in Triage that nobody accepted
/// and that have no triage work of their own, as the tracker would count them.
#[cfg(feature = "fixture")]
fn fixture_waiting(store: Store, project: &str) -> crate::logic::admission::Waiting {
    let all = store.everything.peek().clone();
    let items = all.as_ref().map_or(&[][..], |s| &s.items[..]);
    let listed: Vec<(String, String)> = items
        .iter()
        .filter(|i| {
            i.project.as_deref() == Some(project)
                && i.stage == "triage"
                && i.parent.is_none()
                && !i.accepted
                && !items
                    .iter()
                    .any(|c| c.parent.as_deref() == Some(i.id.as_str()))
        })
        .map(|i| (i.id.clone(), i.title.clone()))
        .collect();
    crate::logic::admission::Waiting {
        project: project.to_string(),
        waiting: listed.len() as u64,
        items: listed,
        more: false,
    }
}

/// Whether the Sources page can call the tracker: a sign-in, and a team to ask.
pub fn sources_access(store: Store) -> crate::logic::sources::Access {
    use crate::logic::sources::Access;
    match &*store.auth.read() {
        Auth::Checking => Access::Checking,
        Auth::Refused(r) => Access::Refused(r.clone()),
        Auth::SignedOut => Access::SignedOut,
        Auth::SignedIn { person, .. } => match &*store.tracker.read() {
            None => Access::SignedOut,
            Some(t) => {
                if crate::logic::sources::pick_team(t.team(), &store.teams.read()).is_some() {
                    Access::Ready
                } else {
                    Access::NoTeam(person.clone())
                }
            }
        },
    }
}

/// A call under the viewer's team for the Sources page, or a failed outcome naming why no one
/// can call. A 401 signs the page out, as any write does.
/// The team the Sources page works in, as [`sources_call`] picks it.
pub fn sources_team(store: Store) -> Option<String> {
    let t = store.tracker.peek().clone()?;
    crate::logic::sources::pick_team(t.team(), &store.teams.peek())
}

/// Fills `buf` from the platform's secure random source: the browser's `crypto`, or the
/// system's. False when there is none, and then nothing may be sealed.
pub fn fill_random(buf: &mut [u8]) -> bool {
    #[cfg(feature = "web")]
    {
        web_sys::window()
            .and_then(|w| w.crypto().ok())
            .is_some_and(|c| c.get_random_values_with_u8_array(buf).is_ok())
    }
    #[cfg(all(not(feature = "web"), feature = "native"))]
    {
        getrandom::fill(buf).is_ok()
    }
    #[cfg(all(not(feature = "web"), not(feature = "native")))]
    {
        let _ = buf;
        false
    }
}

pub async fn sources_call(
    store: Store,
    method: &'static str,
    path: String,
    body: Option<serde_json::Value>,
) -> (Outcome, serde_json::Value) {
    let t = store.tracker.peek().clone();
    let team = t
        .as_ref()
        .and_then(|t| crate::logic::sources::pick_team(t.team(), &store.teams.peek()));
    let (Some(t), Some(team)) = (t, team) else {
        let why = crate::logic::sources::access_message(&sources_access(store));
        return (Outcome::Failed { reason: why }, serde_json::Value::Null);
    };
    let (o, b) = t.team_call(method, &team, &path, body).await;
    signed_out_by(store, &t, &o);
    (o, b)
}

/// Asks a worker for a read-only listing of `source` and waits for it: the check, or why there
/// is none. `draft` tries rules that are not saved yet. `alive` is read before each wait, so a
/// page that moved on stops asking.
pub async fn dry_run(
    store: Store,
    source: String,
    draft: Option<crate::logic::sources::RuleChoice>,
    alive: impl Fn() -> bool,
) -> Option<Result<crate::logic::sources::Check, String>> {
    use crate::logic::signin::encode_component;
    use crate::logic::sources::{
        CHECK_READS, check_delay_ms, choice_body, parse_check, refusal_message,
    };
    let body = match &draft {
        Some(d) => serde_json::json!({ "draft": choice_body(d) }),
        None => serde_json::json!({}),
    };
    let path = format!("sources/{}/check", encode_component(&source));
    let (o, b) = sources_call(store, "POST", path.clone(), Some(body)).await;
    if !matches!(o, Outcome::Ok { .. }) {
        return Some(Err(refusal_message(&o)));
    }
    let mut c = parse_check(&b);
    let mut attempt = 0;
    while let Some(check) = c.as_ref().filter(|c| !c.done && attempt < CHECK_READS) {
        net::sleep(check_delay_ms(attempt)).await;
        attempt += 1;
        if !alive() {
            return None;
        }
        let (o, b) = sources_call(
            store,
            "GET",
            format!("{path}/{}", encode_component(&check.id)),
            None,
        )
        .await;
        if !matches!(o, Outcome::Ok { .. }) {
            return Some(Err(refusal_message(&o)));
        }
        c = parse_check(&b).or(c);
    }
    Some(match c {
        Some(c) if c.done && c.report.is_some() => Ok(c),
        _ => Err(
            "No worker answered. A source's worker must hold its group's lease: is ingest running?"
                .into(),
        ),
    })
}

/// Pauses, resumes or removes the sources, at most a hundred to a call. Resolves to how many
/// went and the refusal that stopped the rest.
pub async fn bulk_sources(
    store: Store,
    verb: crate::logic::sources::Bulk,
    sources: Vec<String>,
) -> (usize, Option<String>) {
    use crate::logic::sources::{MAX_CONNECT, refusal_message};
    let mut done = 0;
    for chunk in sources.chunks(MAX_CONNECT) {
        let (o, _) = sources_call(
            store,
            "POST",
            format!("sources/{}", verb.key()),
            Some(serde_json::json!({ "sources": chunk })),
        )
        .await;
        if !matches!(o, Outcome::Ok { .. }) {
            return (done, Some(refusal_message(&o)));
        }
        done += chunk.len();
    }
    (done, None)
}

/// Reads the open item's activity again from the fold the source holds.
fn refresh_activity(store: Store) {
    let fold = store.fold.peek().clone();
    if let Some(board) = fold {
        read_activity(store, &board.borrow());
    }
}

/// Starts the source. Call once, from the root component. A build with the `fixture` feature
/// shows its built-in log when the link names no gateway session.
pub fn start(mut store: Store) {
    // The tracker sends a failed sign-in back with ?sign_in_error=; it is read once and dropped
    // from the address.
    let (error, rest) = take_error(&net::opened_with());
    if error.is_some() {
        store.sign_in_error.set(error);
        net::set_address(rest.trim_start_matches('?'), false);
    }
    let search = net::opened_with();
    let mut q = parse_query(&search);
    let pick = session::pick_session(&q, session::load());
    // The token never stays in the address, where it would be shared with the link.
    if q.iter().any(|(k, _)| k == "token") {
        q.retain(|(k, _)| k != "token");
        net::set_address(&write_query(&q), false);
    }
    let stream = q
        .iter()
        .find(|(k, _)| k == "stream")
        .map_or("events".to_string(), |(_, v)| v.clone());
    let mut conn = store.conn;
    let view_link = matches!(pick, Pick::Session { .. } | Pick::Refused(_));
    // A new link is a new session: the person signed in under the last one does not carry over.
    if matches!(pick, Pick::Session { fresh: true, .. }) {
        session::forget_person();
    }
    // A reload in this tab signs back in with the person token it kept.
    if let Some(token) = session::load_person() {
        spawn(async move {
            sign_in_person(store, token).await;
        });
    }
    // The built-in fixture has no tracker behind it, so there is no sign-on to ask about.
    let fixture_only = cfg!(feature = "fixture") && matches!(pick, Pick::None);
    if !fixture_only {
        spawn(start_sso(store, view_link, stream.clone()));
    }
    spawn(watch_eligibility(store));
    match pick {
        #[cfg(feature = "fixture")]
        Pick::None => {
            spawn(fixture(store));
        }
        #[cfg(not(feature = "fixture"))]
        Pick::None => conn.set(Conn::Setup),
        Pick::Refused(why) => conn.set(Conn::Refused(why)),
        Pick::Session { session, fresh } => {
            if fresh {
                session::save(&session);
            }
            let url = session
                .gateway
                .clone()
                .unwrap_or_else(|| DEFAULT_GATEWAY.to_string());
            let token = session.token.clone();
            let token: TokenSource = Rc::new(move || Some(token.clone()));
            spawn(follow_live(url, session.room, token, false, stream, store));
            spawn(tick(store));
        }
    }
}

#[cfg(feature = "fixture")]
async fn fixture(mut store: Store) {
    let f = crate::fixture::Fixture::home();
    let board = Rc::new(RefCell::new(Board::new()));
    store.hold(&board);
    for (offset, r) in f.records.iter().enumerate() {
        let _ = board.borrow_mut().apply(offset as u64, r);
    }
    store.now.set(f.now_ms);
    store.host.set("built-in log".into());
    store.conn.set(Conn::Fixture);
    store.publish(&board.borrow(), f.now_ms);
    fixture_demo(store, &f);
}

/// The built-in log can show a signed-in page and a write dialog, for screenshots and for a
/// look at the write flow with no tracker: `as=NAME` signs in as NAME against an address that
/// answers nothing, so every write ends "Not sent", and `dialog=accept|close|block|assign|needs|redo`
/// opens that dialog on the open item. Only a build with the `fixture` feature reads these.
/// One parameter of the link the built-in log was opened with, for screenshots.
#[cfg(feature = "fixture")]
pub fn fixture_param(k: &str) -> Option<String> {
    net::opened_with()
        .trim_start_matches('?')
        .split('&')
        .find_map(|p| p.strip_prefix(k).and_then(|v| v.strip_prefix('=')))
        .map(str::to_string)
}

#[cfg(feature = "fixture")]
fn fixture_demo(mut store: Store, f: &crate::fixture::Fixture) {
    let param = fixture_param;
    if let Some(person) = param("as") {
        let token: TokenSource = Rc::new(|| Some("fixture".to_string()));
        store
            .tracker
            .set(Some(Tracker::new(crate::fixture::TRACKER, token, None)));
        store.auth.set(Auth::SignedIn {
            person,
            email: String::new(),
        });
        store.teams.set(vec!["core".into()]);
        // `admin=0` shows the page as a team member who is not an org admin.
        store.org_admin.set(param("admin").as_deref() != Some("0"));
        // `limit=N` gives the team a review limit, for the review-full line.
        if let Some(n) = param("limit").and_then(|n| n.parse().ok()) {
            store.review_limit.set(n);
        }
    }
    // `marks=a,b` marks rows, and `kind=` picks a kind of Needs you.
    if let Some(m) = param("marks") {
        store.marked.set(m.split(',').map(str::to_string).collect());
    }
    if let Some(k) = param("kind") {
        store
            .kind
            .set(InboxKind::ALL.into_iter().find(|x| x.key() == k));
    }
    // `since=N` marks the viewer as last here when the log held its first N records.
    if let (Some(n), Some(key)) = (
        param("since").and_then(|v| v.parse::<usize>().ok()),
        seen_key_now(store),
    ) {
        let mut b = Board::new();
        for (offset, r) in f.records.iter().take(n).enumerate() {
            let _ = b.apply(offset as u64, r);
        }
        let items = b.snapshot(f.now_ms).items;
        let mark = crate::logic::seen::mark_of(&items, n as f64 - 1.0, f.now_ms);
        store.seen.set(Some((key, mark)));
    }
    // `triage=1` opens Queue triage for the shown project, and `triage=result` shows a result.
    if param("triage").is_some() {
        store.overlay.set(Overlay::QueueTriage);
    }
    // `fdialog=commit|finish|publish|close|reopen|supersede:N|accept:N|reject:N` opens a feature
    // page's dialog, and `new|link|owner|budget` one of its forms.
    if let Some(d) = param("fdialog") {
        use crate::logic::features::{PanelMode, ReasonKind};
        let (what, n) = d.split_once(':').unwrap_or((d.as_str(), ""));
        let n = n.parse::<u32>().ok();
        let panel = |mode| FeatureDialog::Panel {
            mode,
            ruling: n.filter(|_| mode == PanelMode::Supersede),
            proposal: n.filter(|_| mode == PanelMode::Accept),
        };
        let open = match what {
            "commit" => panel(PanelMode::Commit),
            "supersede" => panel(PanelMode::Supersede),
            "accept" => panel(PanelMode::Accept),
            "publish" => FeatureDialog::Publish,
            "reject" => FeatureDialog::Reason {
                kind: ReasonKind::Reject,
                proposal: n,
            },
            "close" => FeatureDialog::Reason {
                kind: ReasonKind::Close,
                proposal: None,
            },
            "reopen" => FeatureDialog::Reason {
                kind: ReasonKind::Reopen,
                proposal: None,
            },
            "new" => FeatureDialog::Create {
                key: crate::logic::feature_forms::request_key(1, 1),
            },
            "link" => FeatureDialog::Edit(EditKind::LinkSpec),
            "owner" => FeatureDialog::Edit(EditKind::Owner),
            "budget" => FeatureDialog::Edit(EditKind::Budget),
            _ => FeatureDialog::None,
        };
        store.feature_dialog.set(open);
    }
    let (Some(d), Some(item)) = (param("dialog"), store.open.peek().clone()) else {
        return;
    };
    match d.as_str() {
        "accept" => confirm(store, ConfirmKind::Accept, std::slice::from_ref(&item)),
        "close" => confirm(store, ConfirmKind::Close, std::slice::from_ref(&item)),
        "block" => open_dialog(store, WriteDialog::Block(item)),
        "assign" => store.dialog.set(WriteDialog::Assign {
            item,
            agents: Some(vec!["sup-a".into(), "sup-b".into(), "sup-c".into()]),
        }),
        "needs" => open_dialog(store, WriteDialog::Needs(item)),
        "redo" => open_dialog(store, WriteDialog::Redo { item, pick: None }),
        _ => {}
    }
}

/// Moves the page's clock on, so "waiting 3h" becomes "waiting 4h" with no new record.
async fn tick(mut store: Store) {
    loop {
        net::sleep(30_000).await;
        store.now.set(net::now_ms());
    }
}

enum Step {
    /// Try again from the cursor, after the backoff; `live` resets the backoff.
    Retry {
        why: String,
        live: bool,
    },
    Stop {
        why: String,
        code: String,
    },
    /// The gateway called the token expired or unknown.
    SignedOut(String),
}

/// Stops following. A view link's saved session is no use to a reload either, so it is forgotten
/// and the next start asks for a new link, as the TypeScript page does; a sign-on session is the
/// sign-on's to end.
fn stop(store: Store, sso: bool, why: String, code: String) {
    if !sso {
        session::forget();
    }
    let mut conn = store.conn;
    conn.set(Conn::Stopped { why, code });
}

/// Follows the room's log. `sso` when the token is the sign-on session's, which the gateway
/// may call expired: it is traded for a new one once before the app stops.
async fn follow_live(
    url: String,
    room: String,
    token: TokenSource,
    sso: bool,
    stream: String,
    mut store: Store,
) {
    store.host.set(gateway_host(&url).to_string());
    store.room.set(room.clone());
    let board = Rc::new(RefCell::new(Board::new()));
    store.hold(&board);
    let mut cursor = 0;
    let mut backoff = Backoff::default();
    let mut renewed = false;
    loop {
        store.conn.set(Conn::Loading { records: cursor });
        let Some(now) = token() else {
            store.conn.set(Conn::Stopped {
                why: "Not signed in".into(),
                code: "signed_out".into(),
            });
            return;
        };
        let s = GatewaySession {
            gateway: Some(url.clone()),
            room: room.clone(),
            token: now,
        };
        match connect(&url, &s, &stream, &board, &mut cursor, store).await {
            Step::SignedOut(why) if sso && !renewed => {
                renewed = true;
                if renew().await.and_then(|s| s.id_token).is_none() {
                    store.conn.set(Conn::Stopped {
                        why,
                        code: "signed_out".into(),
                    });
                    return;
                }
            }
            Step::SignedOut(why) => {
                stop(store, sso, why, "signed_out".into());
                return;
            }
            Step::Stop { why, code } => {
                stop(store, sso, why, code);
                return;
            }
            Step::Retry { why, live } => {
                if live {
                    renewed = false;
                }
                if live {
                    backoff = Backoff::default();
                }
                store.conn.set(Conn::Retrying {
                    secs: backoff.0.div_ceil(1000),
                    why,
                });
                net::sleep(backoff.0).await;
                backoff = backoff.next();
            }
        }
    }
}

/// While the history loads, the page redraws at most this often.
const LOADING_DRAW_MS: f64 = 500.0;

async fn connect(
    url: &str,
    s: &GatewaySession,
    stream: &str,
    board: &RefCell<Board>,
    cursor: &mut u64,
    mut store: Store,
) -> Step {
    let mut socket = match net::open(url).await {
        Ok(socket) => socket,
        Err(why) => return Step::Retry { why, live: false },
    };
    socket.send(join(&s.room, &s.token).to_string());
    let first = match socket.next().await {
        Incoming::Text(t) => GatewayMessage::parse(&t),
        Incoming::Closed => {
            return Step::Retry {
                why: "the gateway closed the connection".into(),
                live: false,
            };
        }
    };
    if let Joined::No { code, message } = Joined::of(&first) {
        socket.close();
        let why = format!(
            "The gateway refused the room: {code}{}",
            if message.is_empty() {
                String::new()
            } else {
                format!(", {message}")
            }
        );
        return if code == "signed_out" {
            Step::SignedOut(why)
        } else if join_fatal(&code) {
            Step::Stop { why, code }
        } else {
            Step::Retry { why, live: false }
        };
    }
    let mut follow = Follow::new(stream, *cursor);
    for frame in follow.start() {
        socket.send(frame.to_string());
    }
    let mut live = false;
    let mut drawn = 0.0;
    loop {
        let text = match socket.next().await {
            Incoming::Text(t) => t,
            Incoming::Closed => {
                *cursor = follow.closed().unwrap_or(follow.cursor());
                return Step::Retry {
                    why: "the connection closed".into(),
                    live,
                };
            }
        };
        // Borrowed only for this call: nothing awaits while the fold is borrowed.
        let step = follow.on_message(&GatewayMessage::parse(&text), &mut board.borrow_mut());
        for frame in step.send {
            socket.send(frame.to_string());
        }
        *cursor = follow.cursor();
        if step.live {
            live = true;
            store.conn.set(Conn::Live);
            store.publish(&board.borrow(), net::now_ms());
        } else if step.applied {
            let now = net::now_ms();
            if live {
                store.publish(&board.borrow(), now);
            } else if now - drawn >= LOADING_DRAW_MS {
                drawn = now;
                store.conn.set(Conn::Loading { records: *cursor });
                store.publish(&board.borrow(), now);
            }
        }
        match step.end {
            None => {}
            Some(Ok(c)) => {
                socket.close();
                *cursor = c;
                return Step::Retry {
                    why: "the gateway could not read the log just now".into(),
                    live,
                };
            }
            Some(Err(e)) => {
                socket.close();
                return Step::Stop {
                    why: e.message,
                    code: e.code,
                };
            }
        }
    }
}

/// Opens a view: draws it and puts it in the address, so a reload or a shared link opens it too.
pub fn open_view(store: Store, v: View) {
    if *store.view.peek() == v && store.feature.peek().is_none() {
        return;
    }
    leave_then(store, false, move || open_view_now(store, v));
}

fn open_view_now(store: Store, v: View) {
    // A sidebar link opens the view plain: a list with no search or filters.
    show_spec(
        store,
        ViewSpec {
            view: v,
            ..ViewSpec::default()
        },
        true,
    );
}

/// Opens the view an address search names, such as a count's `stage=ready` or a saved view,
/// and keeps it in the address so the link can be shared.
pub fn open_search(store: Store, search: &str) {
    show_spec(store, decode_spec(search), true);
}

/// Shows `spec` and writes it to the address. `push` makes a history entry, for a new view;
/// a search or a filter replaces the current one.
pub fn show_spec(mut store: Store, spec: ViewSpec, push: bool) {
    let was = *store.view.peek();
    if store.feature.peek().is_some() {
        store.feature.set(None);
        store.feature_dialog.set(FeatureDialog::None);
    }
    let search = encode_spec(&net::current_search(), &spec);
    // The map's filters belong to the map; it keeps them only while it stays open.
    let map = crate::logic::work_map::decode_map(&search);
    if *store.map.peek() != map {
        store.map.set(map);
    }
    let arch = crate::logic::arch::decode_arch(&search);
    if *store.arch.peek() != arch {
        store.arch.set(arch);
    }
    store.view.set(spec.view);
    store.spec.set(spec);
    settle(store);
    net::set_address(&search, push);
    if was != View::Home && *store.view.peek() == View::Home {
        spawn(refresh_eligibility(store));
    }
}

/// Changes the list in place: the layout, search, a filter or the grouping.
pub fn change_spec(store: Store, f: impl FnOnce(&mut ViewSpec)) {
    let mut next = store.spec.peek().clone();
    f(&mut next);
    show_spec(store, next, false);
}

/// Moves a selection that a fold, a filter or a live record hid to the nearest drawn row.
pub fn settle(mut store: Store) {
    let selected = store.selected.peek().clone();
    if selected.is_none() {
        return;
    }
    let next = {
        let snap = store.snap.peek();
        let Some(snap) = snap.as_ref() else { return };
        let look = Look::peek(store);
        let shown = shown(snap, &look);
        crate::logic::list::settle_selection(&shown, selected.as_deref())
    };
    if next != selected {
        store.selected.set(next);
    }
}

/// What the list is drawn with besides the log: the view as the address has it, what is
/// folded, child cards, and, for Needs you, who is looking, the kind picked and the waits.
pub struct Look {
    pub spec: ViewSpec,
    pub collapsed: Vec<String>,
    pub child_cards: bool,
    pub viewer: Option<String>,
    pub kind: Option<InboxKind>,
    pub waiting: BTreeMap<String, Waiting>,
}

impl Look {
    /// The look as it stands, read without subscribing: for handlers.
    pub fn peek(store: Store) -> Self {
        let spec = store.spec.peek().clone();
        let inbox = spec.view == View::Inbox;
        Look {
            collapsed: store.collapsed.peek().clone(),
            child_cards: *store.child_cards.peek(),
            viewer: signed_in(store),
            kind: *store.kind.peek(),
            waiting: if inbox {
                store.waiting.peek().clone()
            } else {
                BTreeMap::new()
            },
            spec,
        }
    }

    /// The look, read so a component draws again when it changes.
    pub fn read(store: Store) -> Self {
        let spec = store.spec.read().clone();
        let inbox = spec.view == View::Inbox;
        let viewer = match &*store.auth.read() {
            Auth::SignedIn { person, .. } if store.tracker.read().is_some() => Some(person.clone()),
            _ => None,
        };
        Look {
            collapsed: store.collapsed.read().clone(),
            child_cards: *store.child_cards.read(),
            viewer,
            kind: *store.kind.read(),
            waiting: if inbox {
                store.waiting.read().clone()
            } else {
                BTreeMap::new()
            },
            spec,
        }
    }
}

/// What the list draws from, for the view in `look`.
pub fn shown<'a>(snap: &'a Snapshot, look: &'a Look) -> crate::logic::list::Shown<'a> {
    let spec = &look.spec;
    crate::logic::list::Shown {
        items: &snap.items,
        blocked: &snap.blocked,
        view: spec.view,
        query: &spec.query,
        filters: &spec.filters,
        viewer: look.viewer.as_deref(),
        kind: look.kind,
        waiting: Some(&look.waiting),
        child_cards: look.child_cards,
        layout: spec.layout,
        group: spec.group.as_deref(),
        collapsed: &look.collapsed,
    }
}

/// Keeps the saved views in this browser, for every tab.
pub fn keep_saved(mut store: Store, next: Vec<SavedView>) {
    net::local_set(
        VIEWS_KEY,
        &serde_json::to_string(&next).unwrap_or_else(|_| "[]".into()),
    );
    store.saved.set(next);
}

/// Back and forward in the browser move between views.
pub fn follow_history(mut store: Store) {
    let mut rx = net::on_history();
    spawn(async move {
        use futures_util::StreamExt;
        while let Some(search) = rx.next().await {
            let spec = decode_spec(&search);
            store.view.set(spec.view);
            store.spec.set(spec);
            // Back and Forward between projects show the project the address names.
            let project = crate::logic::projects::project_from_search(&search);
            if *store.project.peek() != project {
                scope_to(store, project);
            }
            let feature = crate::logic::views::decode_feature(&search);
            if *store.feature.peek() != feature {
                store.feature.set(feature);
                store.feature_dialog.set(FeatureDialog::None);
            }
            let graph = crate::logic::feature_graph::decode_graph(&search);
            if *store.graph.peek() != graph {
                store.graph.set(graph);
            }
            let map = crate::logic::work_map::decode_map(&search);
            if *store.map.peek() != map {
                store.map.set(map);
            }
            let arch = crate::logic::arch::decode_arch(&search);
            if *store.arch.peek() != arch {
                store.arch.set(arch);
            }
            let open = decode_item(&search);
            if *store.open.peek() != open {
                if open.is_some() {
                    store.selected.set(open.clone());
                }
                store.open.set(open);
                refresh_activity(store);
            }
        }
    });
}

/// The team the link names with `team=`, for the tracker's team routes.
fn link_team() -> Option<String> {
    parse_query(&net::opened_with())
        .into_iter()
        .find(|(k, _)| k == "team")
        .map(|(_, v)| v)
        .filter(|v| !v.is_empty())
}

thread_local! {
    /// The sign-on session: its tokens live here, in memory only, and never in a signal, the
    /// address or storage. The refresh cookie that renews them is HttpOnly.
    static KEEPER: RefCell<Option<Signed>> = const { RefCell::new(None) };
    static RENEWING: RefCell<bool> = const { RefCell::new(false) };
    /// Counts sign-on sessions, so a renewal loop left from an ended one stops.
    static SESSIONS: RefCell<u64> = const { RefCell::new(0) };
    /// The follow of the gateway the sign-on session names, so a sign-out on desktop can stop it.
    static SSO_FOLLOW: RefCell<Option<dioxus::core::Task>> = const { RefCell::new(None) };
}

#[cfg(feature = "native")]
thread_local! {
    /// The desktop or phone app's refresh token, as the keychain also holds it. Never in a
    /// signal.
    static APP_REFRESH: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Dropping this sender ends a wait for the browser.
    static APP_WAIT: RefCell<Option<futures_channel::oneshot::Sender<()>>> =
        const { RefCell::new(None) };
}

fn keeper_session() -> Option<Signed> {
    KEEPER.with(|k| k.borrow().clone())
}

/// Trades the sign-on cookie for new tokens now. Callers at the same time wait for the one
/// request rather than send a second. A failed trade (the tracker down) keeps the old tokens,
/// which may still be good; a signed-out answer drops them.
async fn renew() -> Option<Signed> {
    if RENEWING.with(|r| r.replace(true)) {
        while RENEWING.with(|r| *r.borrow()) {
            net::sleep(50).await;
        }
        return keeper_session();
    }
    let r = refresh_now().await;
    let out = match r {
        Refresh::Signed(s) => {
            KEEPER.with(|k| *k.borrow_mut() = Some(s.clone()));
            Some(s)
        }
        Refresh::SignedOut => {
            KEEPER.with(|k| *k.borrow_mut() = None);
            None
        }
        Refresh::Failed => keeper_session(),
    };
    RENEWING.with(|r| *r.borrow_mut() = false);
    out
}

/// Trades for new tokens: the web build with the tracker's HttpOnly cookie, the desktop app with
/// the refresh token it holds.
async fn refresh_now() -> Refresh {
    #[cfg(not(feature = "native"))]
    return tracker::refresh().await;
    #[cfg(feature = "native")]
    refresh_app().await
}

/// The desktop app trades the refresh token it holds, or the one the keychain kept from the last
/// run, and keeps the next one the tracker answers. A refused token is deleted; a tracker that
/// cannot be reached leaves it for the next try.
#[cfg(feature = "native")]
async fn refresh_app() -> Refresh {
    let Some(base) = net::tracker_base() else {
        return Refresh::SignedOut;
    };
    let held = APP_REFRESH.with(|r| r.borrow().clone());
    let token = match held {
        Some(t) => t,
        None => match crate::native_sign_in::kept(base.clone()).await {
            Some(t) => t,
            None => return Refresh::SignedOut,
        },
    };
    match tracker::app::refresh(&base, &token).await {
        tracker::app::Answer::Signed(s, next) => {
            keep_app_token(base, next).await;
            Refresh::Signed(s)
        }
        tracker::app::Answer::SignedOut => {
            APP_REFRESH.with(|r| *r.borrow_mut() = None);
            crate::native_sign_in::forget(base).await;
            Refresh::SignedOut
        }
        tracker::app::Answer::Failed => {
            APP_REFRESH.with(|h| *h.borrow_mut() = Some(token));
            Refresh::Failed
        }
    }
}

#[cfg(feature = "native")]
async fn keep_app_token(base: String, token: String) {
    APP_REFRESH.with(|r| *r.borrow_mut() = Some(token.clone()));
    crate::native_sign_in::keep(base, token).await;
}

/// What the tracker offers for sign-on: at the page's own origin on the web, at the link's
/// `tracker=` on desktop. Phones sign in with a person token for now.
async fn offer_here() -> Option<Offer> {
    #[cfg(feature = "web")]
    return tracker::offer().await;
    #[cfg(feature = "native")]
    return tracker::app::offer(&net::tracker_base()?).await;
    #[cfg(not(any(feature = "web", feature = "native")))]
    None
}

/// Asks the tracker whether this browser (or, on desktop, the keychain) has a single sign-on
/// session. With one, the app signs in to the tracker with it and, without a view link, follows
/// the gateway the tracker names. Without one it shows the providers. A tracker without single
/// sign-on leaves the app as it was.
async fn start_sso(mut store: Store, view_link: bool, stream: String) {
    let Some(offer) = offer_here().await else {
        return;
    };
    store.offer.set(Some(offer));
    let Some(s) = renew().await else {
        if !view_link && matches!(*store.conn.peek(), Conn::Setup) {
            store.conn.set(Conn::SignIn);
        }
        return;
    };
    signed_on(store, s, view_link, stream).await;
}

/// A sign-on session has begun: keep it renewed, sign in to the tracker with it unless a pasted
/// token already did, and follow its gateway when no view link names one.
async fn signed_on(store: Store, s: Signed, view_link: bool, stream: String) {
    let session = SESSIONS.with(|n| {
        *n.borrow_mut() += 1;
        *n.borrow()
    });
    spawn(keep_session(store, session));
    if session::load_person().is_none() {
        let token: TokenSource = Rc::new(|| keeper_session().map(|s| s.access_token));
        let t = Tracker::new(&net::tracker_base().unwrap_or_default(), token, link_team());
        sign_in_with(store, t, s.email.clone(), None).await;
    }
    if view_link || !matches!(*store.conn.peek(), Conn::Setup | Conn::SignIn) {
        return;
    }
    let (Some(g), Some(_)) = (s.gateway.clone(), s.id_token.as_ref()) else {
        return;
    };
    let token: TokenSource = Rc::new(|| keeper_session().and_then(|s| s.id_token));
    let follow = spawn(follow_live(g.url, g.room, token, true, stream, store));
    SSO_FOLLOW.with(|f| *f.borrow_mut() = Some(follow));
    spawn(tick(store));
}

/// Renews the sign-on session a minute before it expires, and again after a short wait when the
/// tracker cannot be reached. When the tracker ends the session (a sign-out elsewhere, or the
/// person left the team) the page starts over; the desktop app goes back to its sign-in screen.
async fn keep_session(store: Store, session: u64) {
    const RETRY_MS: f64 = 15_000.0;
    loop {
        let wait = keeper_session().map_or(RETRY_MS, |s| renew_in(s.expires_in));
        net::sleep(wait as u32).await;
        if SESSIONS.with(|n| *n.borrow()) != session {
            return;
        }
        let had = keeper_session().is_some();
        match renew().await {
            None if had => {
                session_ended(store);
                return;
            }
            None => return,
            Some(_) => {}
        }
    }
}

/// The sign-on session is over. The web page reloads to its sign-in screen; the desktop app,
/// which has no page to reload, stops following the session's gateway and shows its own.
fn session_ended(store: Store) {
    #[cfg(feature = "web")]
    {
        let _ = store;
        net::reload();
    }
    #[cfg(not(feature = "web"))]
    {
        let mut store = store;
        KEEPER.with(|k| *k.borrow_mut() = None);
        SESSIONS.with(|n| *n.borrow_mut() += 1);
        if let Some(t) = SSO_FOLLOW.with(|f| f.borrow_mut().take()) {
            t.cancel();
            store.snap.set(None);
            store.everything.set(None);
            store.conn.set(Conn::SignIn);
        }
        if session::load_person().is_none() {
            store.tracker.set(None);
            store.teams.set(Vec::new());
            store.org_admin.set(false);
            store.review_limit.set(0);
            store.eligibility.set(None);
            store.auth.set(Auth::SignedOut);
        }
    }
}

/// Signs in through the system browser (desktop and phones): draws PKCE, makes ready for the
/// browser to come back (a listener on this machine, or a phone's `kbl://signed-in` link), opens
/// the tracker's login for `provider`, waits, trades the code and keeps the refresh token in the
/// keychain. A second press while one waits does nothing.
#[cfg(feature = "native")]
pub fn sign_in_app(mut store: Store, provider: String) {
    use crate::native_sign_in::{self as native, Waited};
    if *store.sign_in_waiting.peek() {
        return;
    }
    let Some(base) = net::tracker_base() else {
        return;
    };
    store.sign_in_error.set(None);
    store.sign_in_waiting.set(true);
    let (stop, cancel) = futures_channel::oneshot::channel();
    APP_WAIT.with(|w| *w.borrow_mut() = Some(stop));
    spawn(async move {
        let ended: Result<Option<(Signed, String)>, &'static str> = async {
            let said = |why: &'static str| {
                move |e: String| {
                    dioxus::logger::tracing::warn!("{why} {e}");
                    why
                }
            };
            let pkce = native::draw().map_err(said("KBL could not start the sign-in."))?;
            let waiter = native::begin().await.map_err(said(
                "KBL could not listen for the sign-in on this computer.",
            ))?;
            let login =
                crate::logic::app_sign_in::login_address(&base, &provider, &waiter.redirect, &pkce);
            native::open_browser(login)
                .await
                .map_err(said("KBL could not open your browser for the sign-in."))?;
            match native::wait(waiter, pkce.state.clone(), cancel).await {
                Waited::Code(code) => match tracker::app::token(&base, &code, &pkce.verifier).await
                {
                    tracker::app::Answer::Signed(s, t) => Ok(Some((s, t))),
                    tracker::app::Answer::SignedOut => {
                        Err("The tracker did not take the sign-in. Try again.")
                    }
                    tracker::app::Answer::Failed => {
                        Err("The tracker could not be reached to finish the sign-in.")
                    }
                },
                Waited::Failed(why) => Err(why),
                Waited::TimedOut => Err("The sign-in took too long. Try again."),
                Waited::Cancelled => Ok(None),
            }
        }
        .await;
        APP_WAIT.with(|w| *w.borrow_mut() = None);
        store.sign_in_waiting.set(false);
        match ended {
            Ok(Some((s, refresh))) => {
                keep_app_token(base, refresh).await;
                KEEPER.with(|k| *k.borrow_mut() = Some(s.clone()));
                store.sign_in_open.set(false);
                let q = parse_query(&net::opened_with());
                let view_link = q.iter().any(|(k, _)| k == "token");
                let stream = q
                    .iter()
                    .find(|(k, _)| k == "stream")
                    .map_or("events".to_string(), |(_, v)| v.clone());
                signed_on(store, s, view_link, stream).await;
            }
            Ok(None) => {}
            Err(why) => store.sign_in_error.set(Some(why)),
        }
    });
}

/// Stops waiting for the browser.
#[cfg(feature = "native")]
pub fn cancel_sign_in_app() {
    APP_WAIT.with(|w| w.borrow_mut().take());
}

/// Before the phone app opens another board: ends this run's sign-on session in memory (the
/// keychain keeps each tracker's own) and any wait for the browser, so nothing of the old board's
/// carries over. The board's tasks end with its page.
#[cfg(all(feature = "mobile", not(feature = "desktop")))]
pub fn forget_board() {
    KEEPER.with(|k| *k.borrow_mut() = None);
    RENEWING.with(|r| *r.borrow_mut() = false);
    SESSIONS.with(|n| *n.borrow_mut() += 1);
    SSO_FOLLOW.with(|f| f.borrow_mut().take());
    APP_REFRESH.with(|r| *r.borrow_mut() = None);
    APP_WAIT.with(|w| w.borrow_mut().take());
    net::forget_address();
}

/// Signs in with a pasted person token: None when it worked, or the sentence that says why not.
pub async fn sign_in_person(store: Store, token: String) -> Option<String> {
    let base = net::tracker_base()?;
    let held = token.clone();
    let source: TokenSource = Rc::new(move || Some(held.clone()));
    let t = Tracker::new(&base, source, link_team());
    sign_in_with(store, t, String::new(), Some(token)).await
}

/// The same team checks for a pasted token and a sign-on session. A refused second token leaves
/// a working sign-in as it was; a refused pasted token is not kept for the next reload.
async fn sign_in_with(
    mut store: Store,
    t: Tracker,
    email: String,
    pasted: Option<String>,
) -> Option<String> {
    let before = store.auth.peek().clone();
    let had = store.tracker.peek().is_some() && matches!(before, Auth::SignedIn { .. });
    store.auth.set(Auth::Checking);
    let refuse = |mut store: Store, reason: String| {
        store.auth.set(if had {
            before.clone()
        } else {
            Auth::Refused(reason.clone())
        });
        Some(reason)
    };
    match t.me().await {
        Ok(me) => {
            if let Some(reason) = team_problem(t.team(), &me.teams) {
                return refuse(store, reason);
            }
            match &pasted {
                Some(p) => session::save_person(p),
                None => session::forget_person(),
            }
            let team = t
                .team()
                .map(str::to_string)
                .or_else(|| me.teams.first().cloned());
            let limit = me
                .limits
                .iter()
                .find(|(name, _)| Some(name) == team.as_ref())
                .map_or(0, |(_, l)| *l);
            store.tracker.set(Some(t));
            store.review_limit.set(limit);
            store.teams.set(me.teams);
            store.org_admin.set(me.org_admin);
            store.auth.set(Auth::SignedIn {
                person: me.person,
                email,
            });
            spawn(refresh_eligibility(store));
            None
        }
        Err(o) => {
            if pasted.is_some() && matches!(o, Outcome::Refused { .. }) {
                session::forget_person();
            }
            refuse(store, o.reason())
        }
    }
}

/// Signs out: the token leaves memory and this tab's storage. A sign-on session also ends at
/// the tracker, and the page then reloads to the sign-in screen, which drops the gateway
/// connection made with it.
pub fn sign_out(store: Store) {
    leave_then(store, true, move || sign_out_now(store));
}

fn sign_out_now(mut store: Store) {
    session::forget_person();
    crate::logic::doc_editor::clear_drafts(&mut Drafts);
    store.editing.set(None);
    store.tracker.set(None);
    store.teams.set(Vec::new());
    store.org_admin.set(false);
    store.review_limit.set(0);
    store.eligibility.set(None);
    store.auth.set(Auth::SignedOut);
    if keeper_session().is_some() {
        spawn(async move {
            end_session().await;
            session_ended(store);
        });
    }
}

/// Ends the sign-on session at the tracker.
async fn end_session() {
    #[cfg(not(feature = "native"))]
    tracker::logout().await;
    #[cfg(feature = "native")]
    end_app_session().await;
}

/// Ends the desktop app's session at the tracker and deletes its refresh token from the keychain.
#[cfg(feature = "native")]
async fn end_app_session() {
    let Some(base) = net::tracker_base() else {
        return;
    };
    let token = match APP_REFRESH.with(|r| r.borrow_mut().take()) {
        Some(t) => Some(t),
        None => crate::native_sign_in::kept(base.clone()).await,
    };
    if let Some(t) = token {
        tracker::app::logout(&base, &t).await;
    }
    crate::native_sign_in::forget(base).await;
}

/// Asks the tracker why each agent gets no work, for Home's chain. Only while Home shows: the
/// answer is a snapshot of the tracker's memory and costs a lock on it. A refusal or an older
/// tracker leaves None, which the chain names as a missing signal; a refused token signs out.
pub async fn refresh_eligibility(mut store: Store) {
    let Some(t) = store.tracker.peek().clone() else {
        return;
    };
    if *store.view.peek() != View::Home {
        return;
    }
    let r = t.eligibility().await;
    if store.tracker.peek().as_ref() != Some(&t) {
        return;
    }
    match r {
        Ok(e) => store.eligibility.set(Some(e)),
        Err(Outcome::Refused {
            signed_out: true,
            reason,
            ..
        }) => {
            store.tracker.set(None);
            store.eligibility.set(None);
            store.auth.set(Auth::Refused(reason));
        }
        Err(_) => store.eligibility.set(None),
    }
}

/// While Home shows, asks again every five minutes, so a stale answer does not stand all day.
async fn watch_eligibility(store: Store) {
    loop {
        net::sleep(5 * 60_000).await;
        refresh_eligibility(store).await;
    }
}

/// Whether this build can reach a tracker at all: always on the web, and on desktop and phones
/// only when the link names one.
pub fn tracker_reachable() -> bool {
    net::tracker_base().is_some()
}

/// Whether the viewer can write: signed in to the tracker.
pub fn signed_in(store: Store) -> Option<String> {
    match &*store.auth.peek() {
        Auth::SignedIn { person, .. } if store.tracker.peek().is_some() => Some(person.clone()),
        _ => None,
    }
}

/// Whether the page is showing the built-in log, which has no tracker to write to.
pub fn on_fixture(store: Store) -> bool {
    #[cfg(feature = "fixture")]
    {
        matches!(*store.conn.peek(), Conn::Fixture)
            || store
                .tracker
                .peek()
                .as_ref()
                .is_some_and(|t| t.is_fixture())
    }
    #[cfg(not(feature = "fixture"))]
    {
        let _ = store;
        false
    }
}

/// The item `id` as the log has it now.
pub fn item_now(store: Store, id: &str) -> Option<crate::model::ItemRow> {
    store
        .snap
        .peek()
        .as_ref()
        .and_then(|s| s.items.iter().find(|i| i.id == id).cloned())
}

/// Opens a write dialog, or the sign-in dialog first when nobody is signed in.
pub fn open_dialog(mut store: Store, d: WriteDialog) {
    if signed_in(store).is_none() {
        store.sign_in_open.set(true);
        return;
    }
    let assign = match &d {
        WriteDialog::Assign { item, .. } => Some(item.clone()),
        _ => None,
    };
    store.dialog.set(d);
    // The picker opens at once; the agents fill in when the tracker answers.
    if let (Some(item), Some(t)) = (assign, store.tracker.peek().clone()) {
        spawn(async move {
            let agents = t.agents().await.unwrap_or_default();
            if let WriteDialog::Assign {
                item: open,
                agents: a,
            } = &mut *store.dialog.write()
                && *open == item
            {
                *a = Some(agents);
            }
        });
    }
}

/// Asks to confirm a write that has no undo, for the items that take it.
pub fn confirm(store: Store, kind: ConfirmKind, ids: &[String]) {
    let now = *store.now.peek();
    let list: Vec<String> = ids
        .iter()
        .filter(|id| item_now(store, id).is_some_and(|i| can(kind.kind(), &i, now)))
        .cloned()
        .collect();
    if signed_in(store).is_none() || !list.is_empty() {
        open_dialog(store, WriteDialog::Confirm(kind, list));
    }
}

/// Flags the items for a person, or clears the flag. Unflagging an item an agent released as a
/// wait hands it to the next agent, so that one asks first.
pub fn flag(store: Store, ids: &[String], flagged: bool) {
    let now = *store.now.peek();
    let returns = !flagged
        && ids.iter().any(|id| {
            item_now(store, id)
                .is_some_and(|i| can(WriteKind::Unflag, &i, now) && unflag_returns_wait(&i, now))
        });
    if returns {
        return confirm(store, ConfirmKind::Unflag, ids);
    }
    write(
        store,
        ids.to_vec(),
        if flagged {
            WriteArgs::Flag
        } else {
            WriteArgs::Unflag
        },
    );
}

/// What the keys and the palette act on: the item the panel shows, else the selected row while
/// the list shows it.
pub fn target(store: Store) -> Option<String> {
    if let Some(open) = store.open.peek().clone() {
        return Some(open);
    }
    let id = store.selected.peek().clone()?;
    let snap = store.snap.peek();
    let s = snap.as_ref()?;
    let look = Look::peek(store);
    let rows = shown(s, &look);
    crate::logic::list::shown_rows(&rows)
        .iter()
        .any(|r| r.id == id)
        .then_some(id)
}

/// What a write from the keys, the palette or the bulk bar acts on: the marked items the list
/// shows, else the one item `target` names.
pub fn targets(store: Store) -> Vec<String> {
    let marked = {
        let snap = store.snap.peek();
        let marks = store.marked.peek();
        match snap.as_ref() {
            Some(s) if !marks.is_empty() => {
                let look = Look::peek(store);
                crate::logic::list::marked_shown(&shown(s, &look), &marks)
                    .into_iter()
                    .map(|i| i.id)
                    .collect()
            }
            _ => Vec::new(),
        }
    };
    if marked.is_empty() {
        target(store).into_iter().collect()
    } else {
        marked
    }
}

/// Marks the item for a bulk action, or takes its mark off.
pub fn toggle_mark(mut store: Store, id: &str) {
    let mut m = store.marked.peek().clone();
    if let Some(at) = m.iter().position(|x| x == id) {
        m.remove(at);
    } else {
        m.push(id.to_string());
    }
    store.marked.set(m);
}

/// Marks every row the list shows, or, with `all` false, clears the marks.
pub fn mark_all(mut store: Store, all: bool) {
    let next = if all {
        let snap = store.snap.peek();
        let Some(s) = snap.as_ref() else { return };
        let look = Look::peek(store);
        crate::logic::list::shown_rows(&shown(s, &look))
            .into_iter()
            .map(|i| i.id)
            .collect()
    } else {
        Vec::new()
    };
    store.marked.set(next);
}

/// The assign picker for `id`: nothing for an item that takes no assignee.
pub fn assign(store: Store, id: &str) {
    if item_now(store, id).is_some_and(|i| can_assign(&i)) {
        open_dialog(
            store,
            WriteDialog::Assign {
                item: id.to_string(),
                agents: None,
            },
        );
    }
}

/// The needs dialog for `id`: nothing for an item that takes no needs.
pub fn needs(store: Store, id: &str) {
    if item_now(store, id).is_some_and(|i| can_set_needs(&i)) {
        open_dialog(store, WriteDialog::Needs(id.to_string()));
    }
}

/// Sends a write to each of `ids`, checked against the log as it is now: a confirm dialog may
/// have been open while someone else acted.
pub fn write(store: Store, ids: Vec<String>, args: WriteArgs) {
    let (items, story, answered) = {
        let snap = store.snap.peek();
        let Some(s) = snap.as_ref() else {
            return;
        };
        let first = ids.first().cloned().unwrap_or_default();
        (
            s.items.clone(),
            s.stories.get(&first).cloned(),
            s.answered.get(&first).cloned(),
        )
    };
    let first = ids.first().cloned().unwrap_or_default();
    match &args {
        WriteArgs::Redo {
            from_attempt,
            at,
            note,
        } => {
            // The dialog may have been open while the item changed: refuse before the note is written.
            let item = items.iter().find(|i| i.id == first);
            if let Some(why) = redo_stale(item, story.as_ref(), *from_attempt, *at, note) {
                return send(
                    store,
                    WriteKind::Redo,
                    vec![Job::refused(&first, None, why)],
                );
            }
        }
        WriteArgs::Answer { question, .. } => {
            // Another tab or person answered first: show what they recorded.
            if let Some(why) = already_answered(answered.as_ref(), Some(*question)) {
                let why = format!("{why}. Nothing was sent.");
                return send(
                    store,
                    WriteKind::Answer,
                    vec![Job::refused(&first, Some(*question), why)],
                );
            }
        }
        _ => {}
    }
    let jobs = jobs_for(&ids, &args, &items, &store.writes.peek(), *store.now.peek());
    if !jobs.is_empty() {
        let rest = marks_after(&store.marked.peek(), &ids);
        let mut marked = store.marked;
        if rest.len() != marked.peek().len() {
            marked.set(rest);
        }
        send(store, args.kind(), jobs);
    }
}

/// Undoes the last batch's tier changes, while nobody changed them since.
pub fn undo_last(store: Store) {
    let batch = store.writes.peek().last_batch();
    let items = store
        .snap
        .peek()
        .as_ref()
        .map(|s| s.items.clone())
        .unwrap_or_default();
    if !can_undo(&batch, &items) {
        return;
    }
    let jobs = batch
        .iter()
        .filter(|w| w.status == WriteStatus::Ok)
        .filter_map(|w| w.undo.as_ref())
        .map(|u| Job {
            item: u.item.clone(),
            question: None,
            req: undo_request(u, &items),
            undo: None,
            no_undo: None,
        })
        .collect();
    send(store, WriteKind::Undo, jobs);
}

fn put(mut store: Store, w: Write) {
    let next = put_write(&store.writes.peek(), w);
    store.writes.set(next);
}

/// Sends one write per item, in order, each as its own record: one at a time, so a bulk action
/// never takes more of the team's in-flight slots than one person clicking.
fn send(mut store: Store, kind: WriteKind, jobs: Vec<Job>) {
    let (batch, mut id) = *store.write_seq.peek();
    let batch = batch + 1;
    let list: Vec<Write> = jobs
        .iter()
        .map(|j| {
            id += 1;
            Write {
                id,
                batch,
                kind,
                item: j.item.clone(),
                question: j.question,
                status: WriteStatus::Pending,
                reason: None,
                why: None,
                undo: j.undo.clone(),
                no_undo: j.no_undo.clone(),
            }
        })
        .collect();
    store.write_seq.set((batch, id));
    for w in &list {
        put(store, w.clone());
    }
    // On the root scope: a dialog closes itself as it sends, and `spawn` would drop the request
    // with it and leave the item pending for good.
    dioxus::dioxus_core::spawn_forever(async move {
        for (w, j) in list.into_iter().zip(jobs) {
            let req = match j.req {
                Ok(r) => r,
                Err(why) => {
                    put(
                        store,
                        w.answered(&Outcome::Refused {
                            why: String::new(),
                            reason: why,
                            signed_out: false,
                        }),
                    );
                    continue;
                }
            };
            let t = store.tracker.peek().clone();
            let o = match &t {
                Some(t) => send_one(t, req).await,
                None => Outcome::Failed {
                    reason: "Not signed in to the tracker.".into(),
                },
            };
            let mut done = w.answered(&o);
            if done.why.as_deref() == Some("") {
                done.why = None;
            }
            put(store, done);
            if let Outcome::Refused {
                signed_out: true,
                reason,
                ..
            } = o
                && t.is_some()
                && *store.tracker.peek() == t
            {
                session::forget_person();
                store.tracker.set(None);
                store.auth.set(Auth::Refused(reason));
            }
        }
    });
}

/// One write, with the note a redo names written first.
async fn send_one(t: &Tracker, mut req: crate::logic::writes::Request) -> Outcome {
    if let Some(note) = req.note.take() {
        match t.write(&note).await {
            Outcome::Ok { offset: Some(o) } => req.body["note"] = serde_json::json!(o),
            Outcome::Ok { offset: None } => {
                return Outcome::Failed {
                    reason: "The note was written but the tracker did not say where, so the redo was not sent.".into(),
                };
            }
            o => return o,
        }
    }
    t.write_then(&req).await
}

/// The key of the signed-in viewer's "since you were last here" mark, or None signed out.
fn seen_key_now(store: Store) -> Option<String> {
    let person = signed_in(store)?;
    Some(crate::logic::seen::seen_key(
        &store.host.peek(),
        &store.room.peek(),
        &person,
    ))
}

/// Reads the viewer's mark once the log has caught up: the saved one, or on a first visit the
/// head now, saved so the next visit has something to compare with. Nothing while signed out or
/// still reading the log.
pub fn resolve_seen(mut store: Store) {
    use crate::logic::seen::{STORE_KEY, mark_of, read_marks, with_mark};
    let synced = matches!(*store.conn.peek(), Conn::Live | Conn::Fixture);
    let Some(key) = seen_key_now(store).filter(|_| synced) else {
        if store.seen.peek().is_some() {
            store.seen.set(None);
        }
        return;
    };
    if store.seen.peek().as_ref().is_some_and(|(k, _)| *k == key) {
        return;
    }
    let Some(snap) = store.snap.peek().clone() else {
        return;
    };
    let Some(head) = snap.head else {
        return;
    };
    let marks = read_marks(net::local_get(STORE_KEY).as_deref());
    // The mark the TypeScript page kept for this viewer, read once and moved here.
    let legacy = || {
        let person = signed_in(store)?;
        let old = crate::logic::seen::legacy_key(&store.host.peek(), &store.room.peek(), &person);
        let m = crate::logic::seen::read_legacy(net::local_get(&old).as_deref());
        net::local_remove(&old);
        m
    };
    let mark = match marks.get(&key).cloned().or_else(legacy) {
        Some(m) => {
            if !marks.contains_key(&key) {
                net::local_set(STORE_KEY, &with_mark(marks, &key, m.clone()));
            }
            m
        }
        None => {
            let m = mark_of(&snap.items, head as f64, net::now_ms());
            net::local_set(STORE_KEY, &with_mark(marks, &key, m.clone()));
            m
        }
    };
    store.seen.set(Some((key, mark)));
}

/// Moves the viewer's mark to the log as it is now: what Dismiss does.
pub fn dismiss_seen(mut store: Store) {
    use crate::logic::seen::{STORE_KEY, mark_of, read_marks, with_mark};
    let (Some(key), Some(snap)) = (seen_key_now(store), store.snap.peek().clone()) else {
        return;
    };
    let Some(head) = snap.head else {
        return;
    };
    let mark = mark_of(&snap.items, head as f64, net::now_ms());
    let marks = read_marks(net::local_get(STORE_KEY).as_deref());
    net::local_set(STORE_KEY, &with_mark(marks, &key, mark.clone()));
    store.seen.set(Some((key, mark)));
}

/// Opens feature `id`'s page, or the Features list for None, and keeps it in the address. Opening
/// a page makes a history entry, so Back shows the list again.
pub fn open_feature(store: Store, id: Option<String>) {
    if *store.view.peek() == View::Features && *store.feature.peek() == id {
        return;
    }
    leave_then(store, false, move || open_feature_now(store, id.clone()));
}

fn open_feature_now(mut store: Store, id: Option<String>) {
    let search = crate::logic::views::encode_feature(&net::current_search(), id.as_deref());
    store.view.set(View::Features);
    store.spec.set(ViewSpec {
        view: View::Features,
        ..ViewSpec::default()
    });
    if store.open.peek().is_some() {
        store.open.set(None);
        refresh_activity(store);
    }
    store.feature.set(id);
    store.feature_dialog.set(FeatureDialog::None);
    store
        .graph
        .set(crate::logic::feature_graph::GraphView::default());
    net::set_address(&search, true);
}

/// Changes the feature page's tab, or the graph tab's form, filters or selection, and keeps it
/// in the address. A new tab or form makes a history entry; a filter or a selection does not.
pub fn set_graph(mut store: Store, v: crate::logic::feature_graph::GraphView) {
    let was = store.graph.peek().clone();
    if was == v {
        return;
    }
    let feature = store.feature.peek().clone();
    let search =
        crate::logic::feature_graph::encode_graph(&net::current_search(), &v, feature.as_deref());
    let push = was.tab != v.tab || was.mode != v.mode;
    store.graph.set(v);
    net::set_address(&search, push);
}

/// Changes the work map's form, filters or selection, and keeps it in the address. A new form
/// makes a history entry; a filter or a selection does not.
pub fn set_map(mut store: Store, v: crate::logic::work_map::MapView) {
    let was = store.map.peek().clone();
    if was == v {
        return;
    }
    let search = crate::logic::work_map::encode_map(&net::current_search(), &v);
    let push = was.mode != v.mode;
    store.map.set(v);
    net::set_address(&search, push);
}

/// Moves the architecture map: another repo or element makes a history entry, so Back climbs
/// out again; a selection or a form does not.
pub fn set_arch(mut store: Store, v: crate::logic::arch::ArchView) {
    let was = store.arch.peek().clone();
    if was == v {
        return;
    }
    let search = crate::logic::arch::encode_arch(&net::current_search(), &v);
    let push = was.repo != v.repo || was.at != v.at;
    store.arch.set(v);
    net::set_address(&search, push);
}

/// Asks the tracker for the repos it has architecture files for (`repo` None) or for one repo's
/// tree. A read, though the route is a POST; the built-in log answers from
/// fixtures/architecture.json, KBL's own files.
pub async fn arch_read(store: Store, repo: Option<String>) -> Result<serde_json::Value, String> {
    let body = match &repo {
        Some(r) => serde_json::json!({ "repo": r }),
        None => serde_json::json!({}),
    };
    // The built-in log has its trees on board, signed in or not.
    #[cfg(feature = "fixture")]
    if matches!(*store.conn.peek(), Conn::Fixture)
        || store
            .tracker
            .peek()
            .as_ref()
            .is_some_and(|t| t.is_fixture())
    {
        return Ok(fixture_arch(repo.as_deref()));
    }
    let r = crate::logic::features::Request {
        path: "/v1/work/code/architecture".into(),
        body,
    };
    feature_send(store, r).await.map_err(|(why, _)| why)
}

/// A retro's note and what its signals said (`GET /v1/work/items/{item}/retro`), or why the
/// tracker would not say. The built-in log has no tracker to ask.
pub async fn retro_read(store: Store, item: String) -> Result<serde_json::Value, String> {
    let Some(t) = store.tracker.peek().clone() else {
        return Err(crate::logic::features::SIGNED_OUT.into());
    };
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        return Err("The built-in log has no tracker to read what the signals said.".into());
    }
    let (o, body) = t
        .get_read(
            &format!("/v1/work/items/{item}/retro"),
            "No answer from the tracker.",
        )
        .await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => Ok(body),
        o => Err(crate::logic::features::refusal_text(&o)),
    }
}

/// The built-in log's answer to an architecture read.
#[cfg(feature = "fixture")]
fn fixture_arch(repo: Option<&str>) -> serde_json::Value {
    const TREES: &str = include_str!("../fixtures/architecture.json");
    let all: serde_json::Value = serde_json::from_str(TREES).unwrap_or_default();
    match repo {
        None => serde_json::json!({
            "repos": all.as_object().map(|o| o.iter().map(|(k, v)| serde_json::json!({
                "repo": k,
                "source": v["source"],
                "commit": v["commit"],
                "problems": v["problems"].as_array().map_or(0, Vec::len),
            })).collect::<Vec<_>>()).unwrap_or_default()
        }),
        Some(r) => {
            let mut v = all[r].clone();
            if v.is_null() {
                v = serde_json::json!({ "tree": null, "problems": [] });
            }
            v["repo"] = serde_json::json!(r);
            v
        }
    }
}

/// Every open item on one graph, as the log lays it out now. Reading the snapshot ties the map
/// to new records; the fold lays it out again only after one.
pub fn work_map(store: Store) -> Option<crate::logic::work_map::WorkMap> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().work_map()
}

/// Where `repo`'s open work sits on its architecture `tree`, as the log holds the work now.
/// Reading the snapshot ties the map to new records. None before the log is read.
pub fn arch_places(
    store: Store,
    repo: &str,
    tree: &str,
) -> Option<Result<crate::logic::arch::Places, String>> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    Some(fold.borrow().architecture_places(repo, tree))
}

/// Where the roots `repo` merged in the last `days` struggled, per element of `tree`. Reading
/// the snapshot ties it to new records; the window ends at the page's clock when it is read.
/// None before the log is read.
pub fn arch_hot(
    store: Store,
    repo: &str,
    tree: &str,
    days: u32,
) -> Option<Result<crate::logic::arch::heat::Hot, String>> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    let (from, to) = crate::logic::arch::heat::window_of(days, *store.now.peek());
    Some(fold.borrow().architecture_hotspots(repo, tree, from, to))
}

/// The slice of `repo`'s architecture `tree` that `item`'s work touches, as its agent is given
/// it. Reading the snapshot ties it to new records. None before the log is read.
pub fn arch_slice(
    store: Store,
    repo: &str,
    tree: &str,
    item: &str,
) -> Option<Result<Option<crate::logic::arch::AgentSlice>, String>> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    Some(fold.borrow().architecture_slice(repo, tree, item))
}

/// Opens the architecture map at `v`: from another view, as one step in the history.
pub fn show_arch(mut store: Store, v: crate::logic::arch::ArchView) {
    let spec = ViewSpec {
        view: View::Arch,
        ..ViewSpec::default()
    };
    show_spec(store, spec, true);
    let search = crate::logic::arch::encode_arch(&net::current_search(), &v);
    store.arch.set(v);
    net::set_address(&search, false);
}

/// Feature `id`'s dependency graph as the log lays it out now. Reading the snapshot ties the
/// tab to new records; the fold lays the graph out again only when a link changes.
pub fn feature_graph(store: Store, id: &str) -> Option<crate::logic::feature_graph::FeatureGraph> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().feature_graph(id)
}

/// Feature `id` as the log holds it now. Reading the snapshot ties the page to new records.
pub fn feature_page(store: Store, id: &str) -> Option<crate::logic::features::FeaturePage> {
    let _ = store.snap.read();
    let fold = store.fold.peek().clone()?;
    fold.borrow().feature_page(id)
}

/// The key the tracker's page read is asked under: who is asking and what their permissions
/// depend on in the log.
pub fn viewer_key(person: &str, page: &crate::logic::features::FeaturePage) -> String {
    format!("{person}|{}", crate::logic::features::viewer_stamp(page))
}

/// Reads the feature's artifacts under `key`, unless it was read, or is being read, under the
/// same key and link-queue stamp. A new stamp under the same key reads again with the last
/// answer kept up until the new one lands.
pub fn read_docs(store: Store, key: String, feature: String, stamp: String) {
    let r = store.docs_read.peek().clone();
    if r.key == key && r.stamp == stamp {
        return;
    }
    let fresh = r.key != key;
    ask_docs(store, key, feature, stamp, fresh);
}

/// Reads the artifacts again after a write landed, keeping what shows until the answer.
pub fn reread_docs(store: Store) {
    let r = store.docs_read.peek().clone();
    let Some(feature) = r.key.split_once('|').map(|(_, f)| f.to_string()) else {
        return;
    };
    ask_docs(store, r.key, feature, r.stamp, false);
}

fn ask_docs(mut store: Store, key: String, feature: String, stamp: String, fresh: bool) {
    let Some(t) = store.tracker.peek().clone() else {
        return;
    };
    let kept = store.docs_read.peek().clone();
    store.docs_read.set(DocsRead {
        key: key.clone(),
        stamp: stamp.clone(),
        checking: true,
        page: if kept.key == key && !fresh {
            kept.page
        } else {
            None
        },
        problem: None,
    });
    dioxus::dioxus_core::spawn_forever(async move {
        let answer = docs_answer(store, &t, &feature).await;
        let now = store.docs_read.peek().clone();
        if now.key != key || now.stamp != stamp {
            return;
        }
        store.docs_read.set(match answer {
            Ok(page) => DocsRead {
                key,
                stamp,
                checking: false,
                page: Some(page),
                problem: None,
            },
            Err(why) => DocsRead {
                key,
                stamp,
                checking: false,
                page: None,
                problem: Some(why),
            },
        });
    });
}

async fn docs_answer(
    store: Store,
    t: &Tracker,
    feature: &str,
) -> Result<crate::logic::feature_docs::DocsPage, String> {
    use crate::logic::feature_docs::{docs_get, parse_docs};
    use crate::logic::features::{feature_outcome, refusal_text};
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        return fixture_docs(store, feature);
    }
    let r = docs_get(feature);
    let (o, b) = t
        .post_with(
            &r.path,
            r.body,
            "No answer from the tracker.",
            feature_outcome,
        )
        .await;
    signed_out_by(store, t, &o);
    match o {
        Outcome::Ok { .. } => parse_docs(&b).ok_or_else(|| {
            "The tracker answered with a page this build does not read. Reload the page.".into()
        }),
        o => Err(refusal_text(&o)),
    }
}

/// The built-in log's artifacts: a page written by hand in fixtures/docs.json, since the log
/// holds no ingest reads. The feature's owner may do everything; anyone else may only look.
#[cfg(feature = "fixture")]
fn fixture_docs(
    store: Store,
    feature: &str,
) -> Result<crate::logic::feature_docs::DocsPage, String> {
    const PAGES: &str = include_str!("../fixtures/docs.json");
    let all: serde_json::Value = serde_json::from_str(PAGES).map_err(|e| e.to_string())?;
    let person = signed_in(store).unwrap_or_default();
    let owner = feature_page(store, feature).is_some_and(|f| f.owner == person);
    let empty = serde_json::json!({
        "feature": feature, "docs": [], "viewer": {}
    });
    let mut b = all.get(feature).cloned().unwrap_or(empty);
    for k in ["link", "wire", "decide_links", "analysis", "code_link"] {
        b["viewer"][k] = serde_json::json!(owner);
    }
    b["viewer"]["code_search"] = serde_json::json!(!person.is_empty());
    crate::logic::feature_docs::parse_docs(&b)
        .ok_or_else(|| "The fixture page does not read.".into())
}

/// Asks the tracker what `person` may do on the page, unless it was asked under `key` already.
pub fn read_viewer(store: Store, key: String, feature: String) {
    if store.viewer_read.peek().key() == Some(key.as_str()) {
        return;
    }
    ask_viewer(store, key, feature, true);
}

/// Asks again under the same key, keeping the last answer up until the new one lands, so the
/// commit panel's built list is the tracker's list as it is now.
pub fn reread_viewer(store: Store, key: String, feature: String) {
    let has = matches!(&*store.viewer_read.peek(), ViewerRead::Read(k, _) if *k == key);
    ask_viewer(store, key, feature, !has);
}

fn ask_viewer(mut store: Store, key: String, feature: String, checking: bool) {
    let Some(t) = store.tracker.peek().clone() else {
        return;
    };
    if checking {
        store.viewer_read.set(ViewerRead::Checking(key.clone()));
    }
    dioxus::dioxus_core::spawn_forever(async move {
        let answer = viewer_answer(store, &t, &feature).await;
        // Only the answer for the key still wanted lands.
        if store.viewer_read.peek().key() != Some(key.as_str()) {
            return;
        }
        store.viewer_read.set(match answer {
            Ok(page) => ViewerRead::Read(key, page),
            Err(why) => ViewerRead::Failed(key, why),
        });
    });
}

async fn viewer_answer(
    store: Store,
    t: &Tracker,
    feature: &str,
) -> Result<crate::logic::features::TrackerPage, String> {
    use crate::logic::features::{feature_get, feature_outcome, parse_tracker_page, refusal_text};
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        return fixture_viewer(store, feature);
    }
    let r = feature_get(feature);
    let (o, b) = t
        .post_with(
            &r.path,
            r.body,
            "No answer from the tracker.",
            feature_outcome,
        )
        .await;
    signed_out_by(store, t, &o);
    match o {
        Outcome::Ok { .. } => {
            parse_tracker_page(&b).ok_or_else(|| "The tracker answered without a viewer.".into())
        }
        o => Err(refusal_text(&o)),
    }
}

/// Asks the tracker which features `person` may decide, for Home's lights, unless it was asked
/// under `key` already.
pub fn read_mine(mut store: Store, key: String) {
    if store.mine.peek().key == key {
        return;
    }
    let Some(t) = store.tracker.peek().clone() else {
        return;
    };
    store.mine.set(MineRead {
        key: key.clone(),
        ..MineRead::default()
    });
    dioxus::dioxus_core::spawn_forever(async move {
        let answer = mine_answer(store, &t).await;
        if store.mine.peek().key != key {
            return;
        }
        store.mine.set(match answer {
            Ok((ids, truncated)) => MineRead {
                key,
                ids,
                truncated,
                problem: None,
                answered: true,
            },
            Err(why) => MineRead {
                key,
                problem: Some(why),
                answered: true,
                ..MineRead::default()
            },
        });
    });
}

async fn mine_answer(store: Store, t: &Tracker) -> Result<(Vec<String>, bool), String> {
    use crate::logic::features::{feature_mine, feature_outcome, parse_mine, refusal_text};
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        let _ = store;
        return Ok((Vec::new(), false));
    }
    let r = feature_mine();
    let (o, b) = t
        .post_with(
            &r.path,
            r.body,
            "No answer from the tracker.",
            feature_outcome,
        )
        .await;
    signed_out_by(store, t, &o);
    match o {
        Outcome::Ok { .. } => {
            parse_mine(&b).ok_or_else(|| "The tracker answered without a list.".into())
        }
        o => Err(refusal_text(&o)),
    }
}

/// Asks the tracker whether the signed-in person may create a feature, unless the last answer
/// is still fresh. An error is asked again after its backoff while the list is showing.
pub fn read_create_right(mut store: Store) {
    use crate::logic::feature_forms::{
        RightGot, RightState, right_after, right_backoff, right_needs_read,
    };
    let Some(person) = signed_in(store) else {
        store.create_right.set(None);
        return;
    };
    let now = net::now_ms();
    if !right_needs_read(store.create_right.peek().as_ref(), &person, now) {
        return;
    }
    let prev = store
        .create_right
        .peek()
        .clone()
        .filter(|s| s.person == person);
    store.create_right.set(Some(RightState {
        person: person.clone(),
        got: RightGot::Asking,
        at: now,
        fails: prev.as_ref().map_or(0, |p| p.fails),
    }));
    dioxus::dioxus_core::spawn_forever(async move {
        let got = match create_right_answer(store).await {
            Ok(r) => RightGot::Got(r),
            Err(why) => RightGot::Failed(why),
        };
        if store.create_right.peek().as_ref().map(|s| &s.person) != Some(&person) {
            return;
        }
        let next = right_after(prev.as_ref(), &person, got, net::now_ms());
        let retry = matches!(next.got, RightGot::Failed(_)).then(|| right_backoff(next.fails));
        store.create_right.set(Some(next));
        if let Some(ms) = retry {
            net::sleep(ms as u32 + 50).await;
            if store.feature.peek().is_none() {
                read_create_right(store);
            }
        }
    });
}

async fn create_right_answer(
    store: Store,
) -> Result<crate::logic::feature_forms::CreateRight, String> {
    use crate::logic::feature_forms::parse_create_right;
    use crate::logic::features::{feature_mine, feature_outcome, refusal_text};
    let Some(t) = store.tracker.peek().clone() else {
        return Err(crate::logic::features::SIGNED_OUT.into());
    };
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        // `create=0` shows the list to someone below triager.
        let create = fixture_param("create").as_deref() != Some("0");
        return Ok(crate::logic::feature_forms::CreateRight {
            create,
            role: Some(if create { "triager" } else { "reviewer" }.into()),
        });
    }
    let r = feature_mine();
    let (o, b) = t
        .post_with(
            &r.path,
            r.body,
            "No answer from the tracker.",
            feature_outcome,
        )
        .await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => {
            parse_create_right(&b).ok_or_else(|| "The tracker did not say. Reload the page.".into())
        }
        o => Err(refusal_text(&o)),
    }
}

/// The team's connected sources, a page at a time, for the New feature form; or why they could
/// not be read.
pub async fn feature_sources(
    store: Store,
) -> Result<crate::logic::feature_forms::SourceChoices, String> {
    use crate::logic::signin::encode_component;
    use crate::logic::sources::{parse_sources, refusal_message};
    let mut rows: Vec<(String, String)> = Vec::new();
    let mut after: Option<String> = None;
    for _ in 0..10 {
        let path = match &after {
            Some(a) => format!("sources?limit=100&after={}", encode_component(a)),
            None => "sources?limit=100".to_string(),
        };
        let (o, b) = sources_call(store, "GET", path, None).await;
        if !matches!(o, Outcome::Ok { .. }) {
            return Err(refusal_message(&o));
        }
        let page = parse_sources(&b);
        rows.extend(
            page.rows
                .into_iter()
                .map(|r| (r.source, r.vendor.key().to_string())),
        );
        match page.next {
            Some(n) => after = Some(n),
            None => break,
        }
    }
    Ok(crate::logic::feature_forms::source_choices(&rows))
}

/// The people the owner fields suggest: the viewer, then everyone the log names.
pub fn known_people(store: Store) -> Vec<String> {
    let viewer = signed_in(store);
    let snap = store.snap.peek().clone();
    let Some(snap) = snap else {
        return viewer.into_iter().collect();
    };
    crate::logic::feature_forms::known_people(
        viewer.as_deref(),
        snap.features.iter().map(|f| f.owner.as_str()),
        snap.items.iter().filter_map(|i| i.assignee_person()),
    )
}

/// Sends a feature write. The page shows what it did once the record is on the log, so only a
/// refusal or a failure comes back.
pub async fn feature_write(store: Store, r: crate::logic::features::Request) -> Result<(), String> {
    feature_send(store, r)
        .await
        .map(|_| ())
        .map_err(|(why, _)| why)
}

/// Asks the tracker for a part of the call graph: a symbol search or the slice around a feature's
/// links. A read, though the route is a POST; the built-in log answers from fixtures/docs.json.
pub async fn code_read(
    store: Store,
    r: crate::logic::features::Request,
) -> Result<serde_json::Value, String> {
    #[cfg(feature = "fixture")]
    if store
        .tracker
        .peek()
        .as_ref()
        .is_some_and(|t| t.is_fixture())
    {
        return Ok(fixture_code(&r));
    }
    feature_send(store, r).await.map_err(|(why, _)| why)
}

/// The built-in log's answer to a code read: the slice or the hits written by hand.
#[cfg(feature = "fixture")]
fn fixture_code(r: &crate::logic::features::Request) -> serde_json::Value {
    const PAGES: &str = include_str!("../fixtures/docs.json");
    let all: serde_json::Value = serde_json::from_str(PAGES).unwrap_or_default();
    let feature = r.body["feature"].as_str().unwrap_or_default();
    let repo = r.body["repo"].as_str().unwrap_or_default();
    let page = &all[feature];
    if r.path.ends_with("/slice") {
        serde_json::json!({ "repo": repo, "slice": page["code_slice"][repo] })
    } else if page["code"]["repos"]
        .as_array()
        .is_some_and(|a| a.iter().any(|x| x["repo"] == repo && !x["index"].is_null()))
    {
        page["code_symbols"].clone()
    } else {
        serde_json::json!({ "repo": repo, "index": null, "symbols": [] })
    }
}

/// Sends a feature write and keeps the tracker's answer: the body on success, and the refusal in
/// words with its body otherwise, for a dialog that reads either (a publish's split, the
/// decisions `rulings_moved` carries back).
pub async fn feature_send(
    store: Store,
    r: crate::logic::features::Request,
) -> Result<serde_json::Value, (String, serde_json::Value)> {
    use crate::logic::features::{feature_outcome, refusal_text};
    let Some(t) = store.tracker.peek().clone() else {
        return Err((
            crate::logic::features::SIGNED_OUT.into(),
            serde_json::Value::Null,
        ));
    };
    #[cfg(feature = "fixture")]
    if t.is_fixture() {
        // The built-in log keeps the stored copies of its published commits by hand.
        if r.path == "/v1/work/features/spec/copy" {
            const PAGES: &str = include_str!("../fixtures/docs.json");
            let all: serde_json::Value = serde_json::from_str(PAGES).unwrap_or_default();
            let (f, c) = (
                r.body["feature"].as_str().unwrap_or_default(),
                r.body["commit"].as_str().unwrap_or_default(),
            );
            if let Some(text) = all[f]["copies"][c].as_str() {
                return Ok(serde_json::json!({ "commit": c, "text": text }));
            }
        }
        // And the texts of its linked files at their reads, which the editor starts from.
        if r.path == "/v1/work/features/docs/text" {
            const PAGES: &str = include_str!("../fixtures/docs.json");
            let all: serde_json::Value = serde_json::from_str(PAGES).unwrap_or_default();
            let f = r.body["feature"].as_str().unwrap_or_default();
            let a = r.body["doc"].as_u64().unwrap_or_default();
            let doc = all[f]["docs"]
                .as_array()
                .and_then(|ds| ds.iter().find(|d| d["a"].as_u64() == Some(a)).cloned());
            if let Some(d) = doc
                && let (Some(path), Some(commit)) =
                    (d["path"].as_str(), d["read"]["commit"].as_str())
                && let Some(text) = all[f]["texts"][path].as_str()
            {
                return Ok(serde_json::json!({ "doc": a, "commit": commit, "text": text }));
            }
            return Err(("no copy".into(), serde_json::json!({ "why": "no_copy" })));
        }
        return Err((
            "The built-in log has no tracker, so nothing was sent.".into(),
            serde_json::Value::Null,
        ));
    }
    let (o, body) = t
        .post_with(
            &r.path,
            r.body,
            "No answer from the tracker; it may have been written. The page shows what the log holds.",
            feature_outcome,
        )
        .await;
    signed_out_by(store, &t, &o);
    match o {
        Outcome::Ok { .. } => Ok(body),
        o => Err((refusal_text(&o), body)),
    }
}

/// The drafts the editor keeps, in this browser's storage (for the run in an app window).
pub struct Drafts;

impl crate::logic::doc_editor::DraftStore for Drafts {
    fn get(&self, key: &str) -> Option<String> {
        net::local_get(key)
    }
    fn set(&mut self, key: &str, value: &str) -> bool {
        net::local_try_set(key, value)
    }
    fn remove(&mut self, key: &str) {
        net::local_remove(key);
    }
    fn keys(&self) -> Vec<String> {
        net::local_keys()
    }
}

/// The editor's flow preview of an unsaved text, by the page's own fold: its read and its
/// steps at the items' recorded status. None before the fold loads or for a doc it does not
/// know.
pub fn flow_preview(
    store: Store,
    feature: &str,
    a: u32,
    text: &str,
) -> Option<crate::logic::flow::FlowPreview> {
    let fold = store.fold.peek().clone()?;
    let b = fold.borrow();
    b.flow_preview(feature, a, text)
}

/// The built-in log's copy of a linked file, as if opened from the computer: the tracker
/// never holds a file, so the fixture keeps a few by hand.
#[cfg(feature = "fixture")]
pub fn fixture_text(store: Store, feature: &str, path: &str) -> Option<String> {
    if !store
        .tracker
        .peek()
        .as_ref()
        .is_some_and(|t| t.is_fixture())
    {
        return None;
    }
    const PAGES: &str = include_str!("../fixtures/docs.json");
    let all: serde_json::Value = serde_json::from_str(PAGES).ok()?;
    all[feature]["texts"][path].as_str().map(str::to_string)
}

/// What publishing would do, by the tracker's publish run on the page's own fold.
pub fn publish_preview(
    store: Store,
    feature: &str,
    commit: &str,
    covers: &[u32],
    resplit: bool,
) -> Option<crate::logic::features::PublishPreview> {
    // The person who would publish: the fold checks nothing of them, the tracker's role check
    // is the button's.
    let by = signed_in(store).unwrap_or_else(|| "viewer".into());
    let fold = store.fold.peek().clone()?;
    let b = fold.borrow();
    b.publish_preview(feature, &by, commit, covers, resplit)
}

/// The built-in log's page read: the owner may do everything, anyone else may comment and propose.
#[cfg(feature = "fixture")]
fn fixture_viewer(
    store: Store,
    feature: &str,
) -> Result<crate::logic::features::TrackerPage, String> {
    use crate::logic::features::{TrackerPage, Viewer};
    let person = signed_in(store).unwrap_or_default();
    let page = store
        .fold
        .peek()
        .clone()
        .and_then(|f| f.borrow().feature_page(feature))
        .ok_or_else(|| "That is not a feature.".to_string())?;
    let owner = page.owner == person;
    Ok(TrackerPage {
        viewer: Viewer {
            role: if owner { "admin" } else { "reviewer" }.into(),
            owner,
            decide: owner,
            comment: true,
            propose: true,
            close: owner,
            retry: owner,
            person,
        },
        // The items built on an older decision set, as the tracker's list names them.
        built: page
            .items
            .iter()
            .filter(|i| i.built_on.is_some())
            .map(|i| crate::logic::features::BuiltItem {
                id: i.id.clone(),
                title: i.title.clone(),
                work: i.work.clone(),
                stage: i.stage.clone(),
                built_on: i.built_on,
            })
            .collect(),
        version: page.version,
    })
}
