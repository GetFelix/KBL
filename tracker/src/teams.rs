//! The team table. Each team is a whole tracker of its own: its fold, writer
//! lease, Felix connections and tokens. Nothing in one team's tracker reaches
//! another's, so a lost lease, a log of a newer format or a slow Felix stays in
//! the team it happened to. See "One tracker, many teams" in docs/design.md.

use std::collections::{BTreeMap, HashMap};
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, RwLock};
use std::time::Duration;

use anyhow::Result;
use kbl_core::names::{AgentName, ItemId, Key};
use kbl_core::org::{TeamName, TokenHash};
use kbl_core::org_fold::Principal;
use kbl_core::work_fold::Worker;
use tokio::sync::{Mutex, OwnedSemaphorePermit, Semaphore, mpsc};
use tokio::task::JoinSet;

use crate::auth::SignIn;
use crate::config::{Caller, Tokens, Worker as IngestWorker};
use crate::felix::Broker;
use crate::org::{Org, OrgUnavailable};
use crate::saves::Saves;
use crate::tracker::Tracker;

/// How long a team that is not serving waits between tries to start it.
pub(crate) const RETRY_EVERY: Duration = Duration::from_secs(5);

/// Starts one team's tracker: connects to its namespace, takes its lease and
/// folds its log, as a starting tracker does.
pub(crate) type Starter<B> =
    Arc<dyn Fn(TeamName) -> Pin<Box<dyn Future<Output = Result<Tracker<B>>> + Send>> + Send + Sync>;

/// What a tracker with teams on has beyond its team table.
pub(crate) struct OrgSide<B> {
    pub(crate) org: Arc<Org<B>>,
    pub(crate) start: Starter<B>,
    /// The token file's people, who are org admins and are in every team.
    pub(crate) admins: Tokens,
    pub(crate) inflight: usize,
}

/// Calls in flight per team when `KBL_TEAM_INFLIGHT` is not set.
pub(crate) const DEFAULT_INFLIGHT: usize = 64;

pub(crate) struct Team<B> {
    name: TeamName,
    /// None while the team is not serving: its lease is lost, or it could not
    /// start. Its calls answer 503 until it is back.
    tracker: RwLock<Option<Tracker<B>>>,
    tokens: Tokens,
    inflight: Arc<Semaphore>,
    /// `work_next` waits for work while it holds a slot, so it has a pool of its
    /// own: agents waiting for work cannot take the slots a holder needs to
    /// extend or finish.
    waiting: Arc<Semaphore>,
}

impl<B: Broker> Team<B> {
    pub(crate) fn new(
        name: TeamName,
        tracker: Tracker<B>,
        tokens: Tokens,
        inflight: usize,
    ) -> Self {
        Self::with(name, Some(tracker), tokens, inflight)
    }

    pub(crate) fn unavailable(name: TeamName, tokens: Tokens, inflight: usize) -> Self {
        Self::with(name, None, tokens, inflight)
    }

    fn with(name: TeamName, tracker: Option<Tracker<B>>, tokens: Tokens, inflight: usize) -> Self {
        Self {
            name,
            tracker: RwLock::new(tracker),
            tokens,
            inflight: Arc::new(Semaphore::new(inflight.max(1))),
            waiting: Arc::new(Semaphore::new(inflight.max(1))),
        }
    }
}

impl<B> Team<B> {
    pub(crate) fn name(&self) -> &TeamName {
        &self.name
    }

    /// Whether the token file names an agent of this name in this team.
    pub(crate) fn has_file_agent(&self, agent: &str) -> bool {
        self.tokens.has_agent(agent)
    }

    /// The agents the token file names in this team.
    pub(crate) fn file_agents(&self) -> Vec<AgentName> {
        self.tokens.agent_names()
    }

    /// Whether the token file names an ingest worker of this name in this team.
    pub(crate) fn has_file_ingest(&self, worker: &str) -> bool {
        self.tokens.has_ingest(worker)
    }

    /// Whether the token file names this person in this team.
    pub(crate) fn has_file_person(&self, person: &Key) -> bool {
        self.tokens.has_person(person)
    }

    /// The team's tracker, or none while it is not serving.
    pub(crate) fn tracker(&self) -> Option<Tracker<B>> {
        self.tracker.read().expect("team lock").clone()
    }

    fn set_tracker(&self, tracker: Option<Tracker<B>>) {
        *self.tracker.write().expect("team lock") = tracker;
    }

    /// A slot for one call, or none when the team is at its cap. It does not
    /// wait: a team at its cap answers busy at once rather than queueing work
    /// that holds a connection open.
    pub(crate) fn admit(&self, waits: bool) -> Option<OwnedSemaphorePermit> {
        let pool = if waits { &self.waiting } else { &self.inflight };
        pool.clone().try_acquire_owned().ok()
    }
}

pub(crate) struct Teams<B> {
    table: RwLock<BTreeMap<TeamName, Arc<Team<B>>>>,
    org: Option<OrgSide<B>>,
    /// One team start at a time, so two creates of one team start it once.
    starting: Mutex<()>,
    added: mpsc::UnboundedSender<Arc<Team<B>>>,
    added_rx: Mutex<Option<mpsc::UnboundedReceiver<Arc<Team<B>>>>>,
    /// Sign-in, when configured: its access tokens stand for a person.
    sign_in: Option<Arc<SignIn>>,
    /// Saving docs as pull requests, when configured.
    saves: Option<Arc<Saves>>,
}

/// A team a token is in, and who it is there.
pub(crate) type Found<B> = (Arc<Team<B>>, Caller);

impl<B: Broker> Teams<B> {
    /// Refuses two teams of one name, and a token that would name two callers:
    /// an agent or ingest token is bound to one team, and a person token in
    /// several teams must be the same person in each.
    pub(crate) fn new(teams: Vec<Team<B>>) -> Result<Self> {
        Self::with_org(teams, None)
    }

    /// A table whose teams come from `org.events`. A team that loses its lease
    /// or cannot start is retried in the background instead of stopping the
    /// process, and teams can be added while it runs.
    pub(crate) fn with_org(teams: Vec<Team<B>>, org: Option<OrgSide<B>>) -> Result<Self> {
        let mut table = BTreeMap::new();
        let mut seen: HashMap<&str, (&TeamName, Caller)> = HashMap::new();
        for team in &teams {
            for (token, caller) in team.tokens.entries() {
                if let Some((other, before)) = seen.insert(token, (&team.name, caller.clone())) {
                    let same_person = matches!(
                        (&before, &caller),
                        (Caller::Person(a), Caller::Person(b)) if a == b
                    );
                    anyhow::ensure!(
                        same_person,
                        "a token is listed in teams {other} and {}, and is not one person in both",
                        team.name
                    );
                }
            }
        }
        for team in teams {
            let name = team.name.clone();
            anyhow::ensure!(
                table.insert(name.clone(), Arc::new(team)).is_none(),
                "team {name} is listed twice"
            );
        }
        let (added, added_rx) = mpsc::unbounded_channel();
        Ok(Self {
            table: RwLock::new(table),
            org,
            starting: Mutex::new(()),
            added,
            added_rx: Mutex::new(Some(added_rx)),
            sign_in: None,
            saves: None,
        })
    }

    /// Accepts sign-in's access tokens wherever a person token is accepted.
    pub(crate) fn with_sign_in(mut self, sign_in: Arc<SignIn>) -> Self {
        self.sign_in = Some(sign_in);
        self
    }

    pub(crate) fn sign_in(&self) -> Option<&Arc<SignIn>> {
        self.sign_in.as_ref()
    }

    /// Turns on saving docs as pull requests.
    pub(crate) fn with_saves(mut self, saves: Arc<Saves>) -> Self {
        self.saves = Some(saves);
        self
    }

    pub(crate) fn saves(&self) -> Option<&Arc<Saves>> {
        self.saves.as_ref()
    }

    /// The person a sign-in access token stands for, if it is one.
    fn signed_in(&self, token: &str) -> Option<Key> {
        // Static tokens are never three dot-separated parts of a JWT's shape
        // with a valid signature, so checking costs a signature at most.
        if token.matches('.').count() != 2 {
            return None;
        }
        self.sign_in.as_ref()?.person(token)
    }

    /// The person the token file gives `email` to, in any team.
    pub(crate) fn person_by_email(&self, email: &str) -> Option<Key> {
        self.all()
            .iter()
            .find_map(|t| t.tokens.person_by_email(email))
            .or_else(|| self.org.as_ref()?.admins.person_by_email(email))
    }

    /// Whether `person` still has `email` in the token file, in any team.
    pub(crate) fn still_has(&self, person: &Key, email: &str) -> bool {
        self.person_by_email(email).as_ref() == Some(person)
    }

    fn all(&self) -> Vec<Arc<Team<B>>> {
        self.table
            .read()
            .expect("teams lock")
            .values()
            .cloned()
            .collect()
    }

    pub(crate) fn find(&self, name: &TeamName) -> Option<Arc<Team<B>>> {
        self.table.read().expect("teams lock").get(name).cloned()
    }

    pub(crate) fn org(&self) -> Option<&OrgSide<B>> {
        self.org.as_ref()
    }

    /// The org admin a token names: a person of the token file.
    pub(crate) fn org_admin(&self, token: &str) -> Option<Key> {
        if let Some(person) = self.signed_in(token) {
            let admins = &self.org.as_ref()?.admins;
            return admins.has_person(&person).then_some(person);
        }
        match self.org.as_ref()?.admins.who(token)? {
            Caller::Person(p) => Some(p),
            Caller::Agent(_) | Caller::Ingest(_) => None,
        }
    }

    /// Serves `name` if it is not served yet: starts its tracker, or adds it
    /// as not serving and leaves it to the background retry. Whether it serves.
    pub(crate) async fn ensure(&self, name: &TeamName) -> bool {
        let Some(org) = self.org.as_ref() else {
            return self.find(name).is_some_and(|t| t.tracker().is_some());
        };
        let _one = self.starting.lock().await;
        if let Some(team) = self.find(name) {
            return team.tracker().is_some();
        }
        let tracker = match (org.start)(name.clone()).await {
            Ok(t) => Some(t),
            Err(e) => {
                eprintln!("kbl-tracker: team {name} did not start: {e:#}");
                None
            }
        };
        let serving = tracker.is_some();
        let team = Arc::new(Team::with(
            name.clone(),
            tracker,
            org.admins.people_only(),
            org.inflight,
        ));
        self.table
            .write()
            .expect("teams lock")
            .insert(name.clone(), team.clone());
        let _ = self.added.send(team);
        serving
    }

    /// Whether `agent` is an agent of `team` that is not revoked: by its
    /// token file, or by the org log.
    pub(crate) fn is_team_agent(&self, team: &Team<B>, agent: &Key) -> bool {
        team.has_file_agent(agent.as_str())
            || self
                .org
                .as_ref()
                .is_some_and(|o| o.org.has_agent(&team.name, agent))
    }

    /// Whether `person` is in `team`: by its token file, or by the org log.
    pub(crate) fn is_member(&self, team: &Team<B>, person: &Key) -> bool {
        team.has_file_person(person)
            || self
                .org
                .as_ref()
                .is_some_and(|o| o.org.is_member(&team.name, person))
    }

    /// Whether a token file names this person, so they need no token of their
    /// own to call.
    pub(crate) fn in_token_file(&self, person: &Key) -> bool {
        self.all().iter().any(|t| t.tokens.has_person(person))
            || (self.org.as_ref()).is_some_and(|o| o.admins.has_person(person))
    }

    /// Every team the token belongs to, with who it is there. Each team's
    /// tokens are compared in full, so the time taken does not say where a
    /// token matched. Unavailable when only the org view could know the
    /// token and it cannot answer: it may hold a revoke this tracker missed.
    pub(crate) fn who(&self, token: &str) -> Result<Vec<Found<B>>, OrgUnavailable> {
        let mut found = Vec::new();
        // A signed-in person is in the teams whose token file names them, and
        // those they are a member of on the org log.
        if let Some(person) = self.signed_in(token) {
            for team in self.all() {
                if self.is_member(&team, &person) {
                    found.push((team.clone(), Caller::Person(person.clone())));
                }
            }
            return Ok(found);
        }
        for team in self.all() {
            if let Some(caller) = team.tokens.who(token) {
                found.push((team.clone(), caller));
            }
        }
        // An agent added with `agent add`, or an ingest worker added with
        // `ingest add`, is on org.events, bound to one team.
        match self.org.as_ref().map(|o| o.org.who(token)) {
            Some(Ok(Some(Principal::Agent { team, agent }))) => {
                if let (Some(team), Ok(agent)) = (self.find(&team), AgentName::new(agent.as_str()))
                {
                    found.push((team, Caller::Agent(agent)));
                }
            }
            Some(Ok(Some(Principal::Ingest { team, name }))) => {
                if let Some(team) = self.find(&team) {
                    let worker = IngestWorker {
                        key: name,
                        source: None,
                        team_bound: true,
                    };
                    found.push((team, Caller::Ingest(worker)));
                }
            }
            // A person added with `member add`, in the teams they are a member of.
            Some(Ok(Some(Principal::Person(person)))) => {
                for team in self.all() {
                    if self.is_member(&team, &person)
                        && !found.iter().any(|(t, _)| t.name() == team.name())
                    {
                        found.push((team, Caller::Person(person.clone())));
                    }
                }
            }
            Some(Err(e)) if found.is_empty() => return Err(e),
            _ => {}
        }
        // A delegated worker's token is on its team's work.events. It works only
        // while its supervisor's name still goes with the token it had when it
        // started the worker: a supervisor removed and added again is another
        // identity, and its old workers do not come back with the name.
        let org = self.org.as_ref().map(|o| &*o.org);
        for team in self.all() {
            let Some(tracker) = team.tracker() else {
                continue;
            };
            if let Some(w) = tracker.worker_by_token(token)
                && let Ok(sup) = Key::new(w.supervisor.as_str())
                && supervisor_is(&team, org, &sup, &w.supervisor_token) == Some(true)
            {
                found.push((team.clone(), Caller::Agent(w.worker)));
            }
        }
        Ok(found)
    }

    #[cfg(test)]
    pub(crate) fn get(&self, name: &str) -> Option<Arc<Team<B>>> {
        self.all().into_iter().find(|t| t.name.as_str() == name)
    }

    /// Runs each team's lease renewal and sweep. Without teams on, a team
    /// that loses its lease for good stops here and answers 503 from then on,
    /// and this returns when no team holds its lease. With teams on, such a
    /// team is started again in the background, and this returns only when
    /// the org lease has been lost for its grace period. Either way it returns
    /// at once when a team's maintenance panicked: that team would go on
    /// writing with no sweep.
    pub(crate) async fn maintain(&self) {
        let Some(mut added) = self.added_rx.lock().await.take() else {
            return;
        };
        let mut running = JoinSet::new();
        for team in self.all() {
            running.spawn(self.keep(team));
        }
        let org = self.org.as_ref().map(|o| o.org.clone());
        let org_lost = async move {
            match org {
                Some(org) => org.maintain().await,
                None => std::future::pending().await,
            }
        };
        tokio::pin!(org_lost);
        loop {
            tokio::select! {
                Some(team) = added.recv() => {
                    running.spawn(self.keep(team));
                }
                Some(done) = running.join_next(), if !running.is_empty() => match done {
                    Ok(name) => {
                        eprintln!("kbl-tracker: team {name} lost its writer lease");
                        if running.is_empty() && self.org.is_none() {
                            return;
                        }
                    }
                    Err(e) => {
                        eprintln!("kbl-tracker: a team's maintenance failed: {e}");
                        return;
                    }
                },
                () = &mut org_lost => {
                    eprintln!("kbl-tracker: the org writer lease was lost for too long");
                    return;
                }
            }
        }
    }

    /// One team's maintenance. With teams on it never ends: a lost lease, or
    /// a start that failed, is tried again until the team serves.
    fn keep(&self, team: Arc<Team<B>>) -> impl Future<Output = TeamName> + Send + 'static {
        let start = self.org.as_ref().map(|o| o.start.clone());
        let org = self.org.as_ref().map(|o| o.org.clone());
        async move {
            loop {
                if let Some(tracker) = team.tracker() {
                    tokio::select! {
                        () = tracker.maintain() => {}
                        () = stop_orphaned_workers(&team, org.as_deref(), &tracker) => {}
                    }
                }
                let Some(start) = start.as_ref() else {
                    return team.name.clone();
                };
                if team.tracker().is_some() {
                    eprintln!(
                        "kbl-tracker: team {} lost its writer lease; taking it back",
                        team.name
                    );
                    team.set_tracker(None);
                }
                // A fresh tracker folds the log again, as a restart does: the
                // old fold may miss what another writer added meanwhile.
                loop {
                    tokio::time::sleep(RETRY_EVERY).await;
                    match start(team.name.clone()).await {
                        Ok(tracker) => {
                            team.set_tracker(Some(tracker));
                            eprintln!("kbl-tracker: team {} is serving again", team.name);
                            break;
                        }
                        Err(e) => eprintln!("kbl-tracker: team {} did not start: {e:#}", team.name),
                    }
                }
            }
        }
    }
}

/// How often each team looks for workers whose supervisor is gone.
const ORPHAN_CHECK_EVERY: Duration = Duration::from_secs(5);

/// Whether `sup` is still the agent it was when it started a worker: the
/// same name with the token hashing to `token`, in the token file or on the
/// org log. None when only the org log could say and it cannot answer now.
fn supervisor_is<B: Broker>(
    team: &Team<B>,
    org: Option<&Org<B>>,
    sup: &Key,
    token: &TokenHash,
) -> Option<bool> {
    if team
        .tokens
        .agent_token(sup.as_str())
        .is_some_and(|t| t.ct_eq(token))
    {
        return Some(true);
    }
    match org.map(|o| o.agent_token(&team.name, sup)) {
        None => Some(false),
        Some(Ok(t)) => Some(t.is_some_and(|t| t.ct_eq(token))),
        Some(Err(OrgUnavailable)) => None,
    }
}

/// Stops, for good, the workers of a supervisor that was removed, revoked or
/// given another token, so their holds go back and their tokens die instead
/// of waiting for a supervisor that will not return. Only on evidence: while
/// the org log cannot answer, nothing is stopped.
async fn stop_orphaned_workers<B: Broker>(
    team: &Team<B>,
    org: Option<&Org<B>>,
    tracker: &Tracker<B>,
) {
    loop {
        tokio::time::sleep(ORPHAN_CHECK_EVERY).await;
        if let Err(e) = stop_orphans(team, org, tracker).await {
            eprintln!(
                "kbl-tracker: team {}: stopping the workers of a removed supervisor: {e}",
                team.name
            );
        }
    }
}

/// One pass of [`stop_orphaned_workers`]. Answers the items released.
pub(crate) async fn stop_orphans<B: Broker>(
    team: &Team<B>,
    org: Option<&Org<B>>,
    tracker: &Tracker<B>,
) -> Result<Vec<ItemId>, crate::tracker::Error> {
    let gone = |w: &Worker| {
        TokenHash::parse(&w.supervisor_token_sha256)
            .is_ok_and(|t| supervisor_is(team, org, &w.supervisor, &t) == Some(false))
    };
    tracker.stop_workers(gone).await
}
