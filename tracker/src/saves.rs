//! Saving a doc as a pull request: the saves waiting on GitHub's user flow
//! and the ones running. Docs: docs/design/spec-editor.md#saving-as-a-pull-request.
//!
//! The doc's text and the person's token live in memory only, and only for
//! one save: the text from `docs/save` until GitHub sends the browser back
//! (ten minutes at most), the token from the code exchange until the commit
//! and the pull request are made. Neither is written to the log, a cache, a
//! file or a log line. A restart loses both, and the save ends as `expired`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::Mutex;

use kbl_core::names::{ItemId, Key};
use kbl_core::org::TeamName;
use kbl_core::work::SaveMode;

use crate::auth::{Clock, Fail, draw, hash, jwt, provider, system_clock};

pub(crate) mod github;
pub(crate) mod settings;

use github::GitHub;
pub(crate) use settings::{CALLBACK_PATH, SaveSettings};

/// How long a save may wait for GitHub to send the browser back.
pub(crate) const PENDING_SECS: u64 = 600;
/// Saves waiting at once, across people. Each holds up to `MAX_TEXT`.
pub(crate) const MAX_PENDING: usize = 256;
/// Saves one person may have waiting; past it their oldest goes.
pub(crate) const MAX_PENDING_PER_PERSON: usize = 4;
/// The largest doc text a save takes.
pub(crate) const MAX_TEXT: usize = 256 * 1024;
/// One save of a doc per person in this many seconds.
pub(crate) const DOC_EVERY_SECS: u64 = 10;
/// Saves per person per hour.
pub(crate) const PER_HOUR: usize = 30;
/// How long an app's start link works, once.
pub(crate) const TICKET_SECS: u64 = 120;
/// Where an app's start link points.
pub(crate) const START_PATH: &str = "/v1/docs/save/start";

/// A save the person asked for, waiting for GitHub to send the browser back.
pub(crate) struct Pending {
    pub(crate) team: TeamName,
    pub(crate) feature: ItemId,
    pub(crate) doc: u32,
    pub(crate) person: Key,
    /// The person was an org admin by their token when they asked: no org
    /// log grant to check again at the callback.
    pub(crate) org_admin: bool,
    pub(crate) base: String,
    pub(crate) mode: SaveMode,
    pub(crate) text: String,
    pub(crate) digest: String,
    pub(crate) return_to: String,
    /// Asked from a desktop or phone app: started by a start link, and the
    /// GitHub account must be the person's.
    pub(crate) app: bool,
    verifier: String,
    /// The hash of the binding cookie's value.
    binding: String,
    until: u64,
}

/// What a started save hands the browser.
pub(crate) struct Started {
    pub(crate) authorize_url: String,
    /// The binding cookie's value.
    pub(crate) binding: String,
    /// For an app's save, the one-time ticket of its start link, which hands
    /// the authorize URL and the binding cookie to the browser it is opened in.
    pub(crate) ticket: Option<String>,
}

/// An app's save waiting for its start link to be opened.
struct Ticket {
    authorize_url: String,
    binding: String,
    until: u64,
}

/// Why a save was not started.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum NotStarted {
    /// Over a rate limit: try again after this many seconds.
    Limited(u64),
    /// Too many saves waiting, or no randomness.
    Busy,
}

/// A save that may start: who, which doc and the text.
pub(crate) struct Ask {
    pub(crate) team: TeamName,
    pub(crate) feature: ItemId,
    pub(crate) doc: u32,
    pub(crate) person: Key,
    pub(crate) org_admin: bool,
    pub(crate) base: String,
    pub(crate) mode: SaveMode,
    pub(crate) text: String,
    pub(crate) digest: String,
    pub(crate) return_to: String,
    pub(crate) app: bool,
}

#[derive(Default)]
struct Limits {
    /// When each person last saved each doc.
    last: HashMap<(Key, TeamName, ItemId, u32), u64>,
    /// When each person's saves of the last hour started.
    hour: HashMap<Key, VecDeque<u64>>,
}

pub(crate) struct Saves {
    pub(crate) settings: SaveSettings,
    pub(crate) github: GitHub,
    /// By the hash of the save's `state`.
    pending: Mutex<HashMap<String, Pending>>,
    /// By the hash of the ticket of an app's start link.
    tickets: Mutex<HashMap<String, Ticket>>,
    /// The docs whose save this process is running, from the code exchange
    /// to the outcome. A save the fold has pending and that is not here was
    /// lost to a restart.
    running: Mutex<HashSet<(TeamName, ItemId, u32)>>,
    limits: Mutex<Limits>,
    clock: Clock,
}

impl Saves {
    pub(crate) fn new(settings: SaveSettings) -> Self {
        Self::with_clock(settings, system_clock())
    }

    pub(crate) fn with_clock(settings: SaveSettings, clock: Clock) -> Self {
        Self {
            github: GitHub::new(&settings),
            settings,
            pending: Mutex::new(HashMap::new()),
            tickets: Mutex::new(HashMap::new()),
            running: Mutex::new(HashSet::new()),
            limits: Mutex::new(Limits::default()),
            clock,
        }
    }

    fn now(&self) -> u64 {
        (self.clock)()
    }

    /// Counts a save against the person's limits, or says when they may
    /// save again. Counted only once every other check passed.
    fn admit(&self, ask: &Ask) -> Result<(), NotStarted> {
        let now = self.now();
        let mut l = self.limits.lock().expect("limits lock");
        l.last.retain(|_, at| now < *at + DOC_EVERY_SECS);
        let key = (
            ask.person.clone(),
            ask.team.clone(),
            ask.feature.clone(),
            ask.doc,
        );
        if let Some(at) = l.last.get(&key) {
            return Err(NotStarted::Limited(at + DOC_EVERY_SECS - now));
        }
        l.hour.retain(|_, times| {
            while times.front().is_some_and(|t| now >= t + 3600) {
                times.pop_front();
            }
            !times.is_empty()
        });
        let times = l.hour.entry(ask.person.clone()).or_default();
        if times.len() >= PER_HOUR {
            let first = times.front().copied().unwrap_or(now);
            return Err(NotStarted::Limited(first + 3600 - now));
        }
        times.push_back(now);
        l.last.insert(key, now);
        Ok(())
    }

    /// Keeps the save in memory and answers where to send the browser.
    pub(crate) fn start(&self, ask: Ask) -> Result<Started, NotStarted> {
        let busy = |_: Fail| NotStarted::Busy;
        let (state, verifier, binding) = (
            draw().map_err(busy)?,
            draw().map_err(busy)?,
            draw().map_err(busy)?,
        );
        let now = self.now();
        {
            let mut pending = self.pending.lock().expect("pending lock");
            pending.retain(|_, p| p.until > now);
            if pending.len() >= MAX_PENDING {
                return Err(NotStarted::Busy);
            }
        }
        self.admit(&ask)?;
        let challenge =
            jwt::b64(ring::digest::digest(&ring::digest::SHA256, verifier.as_bytes()).as_ref());
        let authorize_url =
            self.github
                .authorize_url(&self.settings.redirect_uri(), &state, &challenge);
        let mut pending = self.pending.lock().expect("pending lock");
        let mut theirs: Vec<(String, u64)> = pending
            .iter()
            .filter(|(_, p)| p.person == ask.person)
            .map(|(k, p)| (k.clone(), p.until))
            .collect();
        if theirs.len() >= MAX_PENDING_PER_PERSON {
            theirs.sort_by_key(|(_, until)| *until);
            pending.remove(&theirs[0].0);
        }
        if pending.len() >= MAX_PENDING {
            return Err(NotStarted::Busy);
        }
        let ticket = if ask.app {
            let ticket = draw().map_err(busy)?;
            let mut tickets = self.tickets.lock().expect("tickets lock");
            tickets.retain(|_, t| t.until > now);
            if tickets.len() >= MAX_PENDING {
                return Err(NotStarted::Busy);
            }
            tickets.insert(
                hash(&ticket),
                Ticket {
                    authorize_url: authorize_url.clone(),
                    binding: binding.clone(),
                    until: now + TICKET_SECS,
                },
            );
            Some(ticket)
        } else {
            None
        };
        pending.insert(
            hash(&state),
            Pending {
                team: ask.team,
                feature: ask.feature,
                doc: ask.doc,
                person: ask.person,
                org_admin: ask.org_admin,
                base: ask.base,
                mode: ask.mode,
                text: ask.text,
                digest: ask.digest,
                return_to: ask.return_to,
                app: ask.app,
                verifier,
                binding: hash(&binding),
                until: now + PENDING_SECS,
            },
        );
        Ok(Started {
            authorize_url,
            binding,
            ticket,
        })
    }

    /// The authorize URL and binding cookie value an app's start link holds,
    /// once and within `TICKET_SECS`.
    pub(crate) fn redeem(&self, ticket: &str) -> Option<(String, String)> {
        let now = self.now();
        let t = self
            .tickets
            .lock()
            .expect("tickets lock")
            .remove(&hash(ticket))?;
        (t.until > now).then_some((t.authorize_url, t.binding))
    }

    /// Takes the save `state` names, if it is in time and `binding` is the
    /// cookie of the browser that started it. Taken once: a second callback
    /// with the same state finds nothing.
    pub(crate) fn take(&self, state: &str, binding: Option<&str>) -> Option<(Pending, String)> {
        let now = self.now();
        let mut pending = self.pending.lock().expect("pending lock");
        pending.retain(|_, p| p.until > now);
        let key = hash(state);
        let bound = binding.is_some_and(|b| {
            pending
                .get(&key)
                .is_some_and(|p| provider::same(&hash(b), &p.binding))
        });
        if !bound {
            return None;
        }
        let p = pending.remove(&key)?;
        let verifier = p.verifier.clone();
        Some((p, verifier))
    }

    /// Marks the doc's save as running here. False when one already is.
    pub(crate) fn run(&self, team: &TeamName, feature: &ItemId, doc: u32) -> bool {
        self.running
            .lock()
            .expect("running lock")
            .insert((team.clone(), feature.clone(), doc))
    }

    pub(crate) fn done(&self, team: &TeamName, feature: &ItemId, doc: u32) {
        self.running
            .lock()
            .expect("running lock")
            .remove(&(team.clone(), feature.clone(), doc));
    }

    /// Whether a save of the doc is running in this process.
    pub(crate) fn is_running(&self, team: &TeamName, feature: &ItemId, doc: u32) -> bool {
        self.running
            .lock()
            .expect("running lock")
            .contains(&(team.clone(), feature.clone(), doc))
    }

    /// Saves waiting for GitHub, for a test that checks none outlive their time.
    #[cfg(test)]
    pub(crate) fn waiting(&self) -> usize {
        let now = self.now();
        let mut pending = self.pending.lock().expect("pending lock");
        pending.retain(|_, p| p.until > now);
        pending.len()
    }

    /// Forgets every waiting and running save, as a restart does.
    #[cfg(test)]
    pub(crate) fn forget(&self) {
        self.pending.lock().expect("pending lock").clear();
        self.tickets.lock().expect("tickets lock").clear();
        self.running.lock().expect("running lock").clear();
    }
}
