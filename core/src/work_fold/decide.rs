//! `/decide` from an upstream comment (docs/design/feature-spaces.md#upstream):
//! the mapping from an upstream account to a person, and the commands that
//! commit a ruling as that person. An account is its numeric id: a login can be
//! renamed and then taken by someone else, so it is only ever shown.
//!
//! The fold keeps what it can check from the log: the mapping, the proposal,
//! the digest, the times and the bounds. It cannot read `org.events`, so the
//! tracker checks that the mapped person still holds the decider grant and
//! passes the answer in. Ingest only relays a comment. Nothing here is
//! written by a person's token except a challenge and an org admin's mapping.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use super::Feature;
use super::{Reject, State};
use crate::names::{ItemId, Key};
use crate::work::{
    Actor, DECIDE_HOLD_MS, DECIDE_MAX_AGE_MS, DECIDE_WINDOW_MS, DecideOutcome, DecideWhy,
    LOGIN_CHALLENGE_TTL_MS, MAX_CHALLENGES, MAX_CHALLENGES_PER_PERSON, MAX_FEATURE_FIELD,
    MAX_LIMITED_NOTES, MAX_LOGIN, MAX_LOGINS, MAX_LOGINS_PER_PERSON, MAX_REFUSED_DECIDES,
    MAX_REFUSED_PER_USER, MAX_UNMAPPED_DECIDES, MIN_DECIDE_DIGEST, WorkLogged, WorkRecord,
};

/// How far ahead of the tracker's clock a comment's time may be.
const MAX_SKEW_MS: u64 = 60_000;

/// An upstream account that maps to a person.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginMap {
    pub source: String,
    /// The account's numeric id upstream. The mapping is matched on this.
    pub user_id: u64,
    /// The login when it was mapped, lower case. Shown, never matched.
    pub login: String,
    pub person: Key,
    /// Who wrote the mapping: the person after a proof, or the org admin.
    pub by: Key,
    pub at: u64,
    pub at_ms: u64,
    /// The comment that proved it; none when an org admin vouched.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// A challenge a person started and has not yet proven.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LoginChallengeNote {
    pub source: String,
    pub login: String,
    pub person: Key,
    /// SHA-256 of the code, in hex.
    pub digest: String,
    pub at_ms: u64,
}

/// A `/decide` command the feature handled, shown with who and why.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecideNote {
    pub comment: String,
    pub user_id: u64,
    pub login: String,
    pub p: u32,
    pub outcome: DecideOutcome,
    pub at: u64,
    pub at_ms: u64,
}

/// A `/decide` comment as ingest read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DecideCmd {
    pub item: ItemId,
    pub comment: String,
    /// The comment author's numeric id upstream.
    pub user_id: u64,
    /// Lower case, for display.
    pub login: String,
    /// The proposal named; 0 when the command named none.
    pub p: u32,
    /// Lower-case hex as typed; empty when the command had none.
    pub digest: String,
    pub created_ms: u64,
    pub edited: bool,
}

/// What to do with a command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Verdict {
    /// Already handled: nothing to write.
    Seen,
    /// A cap is in force and its notes have no room left: nothing to write,
    /// and the command stays pending until the window frees room.
    Full,
    /// The feature is closed or unknown.
    Closed,
    Refuse {
        why: DecideWhy,
        person: Option<Key>,
    },
    /// Write the commit of this proposal as `person`.
    Commit {
        person: Key,
    },
}

/// The hex SHA-256 a `/decide` command names: of the title and text a
/// ruling would be committed with.
pub fn decide_digest(title: &str, text: &str) -> String {
    hex(Sha256::digest(
        format!("kbl-decide/1\n{title}\n{text}").as_bytes(),
    ))
}

/// The hex SHA-256 of a login challenge's code.
pub fn challenge_digest(code: &str) -> String {
    hex(Sha256::digest(format!("kbl-login/1\n{code}").as_bytes()))
}

fn hex(bytes: impl AsRef<[u8]>) -> String {
    use std::fmt::Write as _;
    bytes.as_ref().iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    })
}

fn is_hex(s: &str) -> bool {
    s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// A login the fold accepts: lower-case letters, digits and `-_.`.
fn login_ok(login: &str) -> bool {
    !login.is_empty()
        && login.len() <= MAX_LOGIN
        && login.bytes().all(|b| {
            b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_' | b'.')
        })
}

fn source_ok(source: &str) -> Result<(), Reject> {
    if source.is_empty() {
        return Err(Reject::MissingField);
    }
    if source.len() > MAX_FEATURE_FIELD {
        return Err(Reject::TooLong);
    }
    Ok(())
}

/// What a feature's refused `/decide` notes of the last day add up to for one
/// account. Commits never count, so a decider who rules often is not shut out,
/// and nothing counts for longer than the window, so no total can close a
/// feature to commands.
struct Window {
    /// This account's refused notes.
    own: usize,
    /// All refused notes.
    all: usize,
    /// Refused notes for accounts nobody mapped.
    unmapped: usize,
    /// Notes saying a cap was reached.
    limited: usize,
}

impl Window {
    fn of(f: &Feature, user_id: u64, now_ms: u64) -> Self {
        let mut w = Window {
            own: 0,
            all: 0,
            unmapped: 0,
            limited: 0,
        };
        let recent = f
            .decides
            .iter()
            .filter(|d| d.at_ms.saturating_add(DECIDE_WINDOW_MS) > now_ms);
        for d in recent {
            let DecideOutcome::Refused { why, .. } = &d.outcome else {
                continue;
            };
            if *why == DecideWhy::RateLimited {
                w.limited += 1;
                continue;
            }
            w.all += 1;
            w.own += usize::from(d.user_id == user_id);
            w.unmapped += usize::from(*why == DecideWhy::Unmapped);
        }
        w
    }

    /// Whether a note saying a cap was reached may be written for a command
    /// written at `created_ms` and handled at `now_ms`. A command that has
    /// waited [`DECIDE_HOLD_MS`] may use a second room of the same size, so
    /// a cap that stays in force never leaves a command with no answer.
    fn room_for_cap_note(&self, created_ms: u64, now_ms: u64) -> bool {
        let waited = now_ms.saturating_sub(created_ms) > DECIDE_HOLD_MS;
        self.limited < MAX_LIMITED_NOTES * (1 + usize::from(waited))
    }

    /// Whether a command from an account (`unmapped` or not) is over a cap.
    fn capped(&self, unmapped: bool) -> bool {
        self.own >= MAX_REFUSED_PER_USER
            || self.all >= MAX_REFUSED_DECIDES
            || (unmapped && self.unmapped >= MAX_UNMAPPED_DECIDES)
    }
}

impl State {
    /// The mapping for upstream account `user_id` on `source`.
    pub fn login_map(&self, source: &str, user_id: u64) -> Option<&LoginMap> {
        self.logins
            .iter()
            .find(|m| m.source == source && m.user_id == user_id)
    }

    /// Whether `digest` (hex, at least [`MIN_DECIDE_DIGEST`] digits) starts the
    /// digest of the proposal's title and text.
    fn digest_names(digest: &str, title: &str, text: &str) -> bool {
        digest.len() >= MIN_DECIDE_DIGEST
            && digest.len() <= 64
            && is_hex(digest)
            && decide_digest(title, text).starts_with(digest)
    }

    /// What the tracker does with `cmd` read at `now_ms`. `may` says whether
    /// the mapped person holds the decider grant for this feature right now:
    /// the tracker reads it from the org log at the moment of the call.
    pub fn decide_verdict(
        &self,
        cmd: &DecideCmd,
        now_ms: u64,
        may: impl FnOnce(&Key) -> bool,
    ) -> Verdict {
        let Some(f) = self.features.get(&cmd.item) else {
            return Verdict::Closed;
        };
        let Some(target) = self.items.get(&cmd.item).and_then(|i| i.target.as_ref()) else {
            return Verdict::Closed;
        };
        if f.closed.is_some() {
            return Verdict::Closed;
        }
        if f.decides.iter().any(|d| d.comment == cmd.comment) {
            return Verdict::Seen;
        }
        let mapped = self.login_map(&target.source, cmd.user_id);
        let person = mapped.map(|m| m.person.clone());
        let refuse = |why| Verdict::Refuse {
            why,
            person: person.clone(),
        };
        let window = Window::of(f, cmd.user_id, now_ms);
        // Before the cap's note, so a cap that holds a command cannot keep it
        // past the age after which it is refused anyway. The refusal counts
        // in the same daily caps as any other, so over a cap the command is
        // dropped with no note (final, nothing written). Only for a mapped
        // account: an unmapped one is capped on its notes.
        if mapped.is_some() && now_ms.saturating_sub(cmd.created_ms) > DECIDE_MAX_AGE_MS {
            return if window.capped(false) {
                Verdict::Seen
            } else {
                refuse(DecideWhy::TooOld)
            };
        }
        // A cap says so in a note the sender can read, as far as the room for
        // such notes goes.
        if window.capped(mapped.is_none()) {
            return if window.room_for_cap_note(cmd.created_ms, now_ms) {
                refuse(DecideWhy::RateLimited)
            } else {
                Verdict::Full
            };
        }
        let Some(m) = mapped else {
            return refuse(DecideWhy::Unmapped);
        };
        // Checked in this order (a mapped account's age comes first), so a refusal names the first thing wrong.
        if cmd.created_ms < m.at_ms {
            return refuse(DecideWhy::BeforeMapping);
        }
        if !may(&m.person) {
            return refuse(DecideWhy::NotDecider);
        }
        if cmd.p == 0 || cmd.digest.is_empty() {
            return refuse(DecideWhy::BadCommand);
        }
        let Some(prop) = f.proposal(cmd.p) else {
            return refuse(DecideWhy::UnknownProposal);
        };
        if prop.state != super::ProposalState::Open {
            return refuse(DecideWhy::AlreadyDecided);
        }
        if cmd.edited {
            return refuse(DecideWhy::EditedCommand);
        }
        // A comment from the future is not one anyone read: ingest's word is not enough.
        if cmd.created_ms > now_ms.saturating_add(MAX_SKEW_MS) {
            return refuse(DecideWhy::BadCommand);
        }
        if cmd.created_ms <= prop.at_ms {
            return refuse(DecideWhy::BeforeProposal);
        }
        if prop.source_change.is_some() {
            return refuse(DecideWhy::SourceChanged);
        }
        if !Self::digest_names(&cmd.digest, &prop.title, &prop.text) {
            return refuse(DecideWhy::DigestMismatch);
        }
        Verdict::Commit {
            person: m.person.clone(),
        }
    }

    /// The records that handle `cmd` after a verdict: for a refusal the note
    /// alone, for a commit the accept, the ruling and the note, in the order
    /// the tracker writes them. None for a verdict that writes nothing.
    pub fn decide_records(&self, cmd: &DecideCmd, verdict: &Verdict) -> Vec<WorkRecord> {
        let note = |outcome| WorkRecord::DecideHandled {
            item: cmd.item.clone(),
            comment: cmd.comment.clone(),
            user_id: cmd.user_id,
            login: cmd.login.clone(),
            p: cmd.p,
            digest: cmd.digest.clone(),
            created_ms: cmd.created_ms,
            edited: cmd.edited,
            outcome,
        };
        match verdict {
            Verdict::Refuse { why, person } => vec![note(DecideOutcome::Refused {
                why: *why,
                person: person.clone(),
            })],
            Verdict::Commit { person } => {
                let Some(f) = self.features.get(&cmd.item) else {
                    return Vec::new();
                };
                let Some(prop) = f.proposal(cmd.p) else {
                    return Vec::new();
                };
                let ruling = f.next_ruling();
                vec![
                    WorkRecord::ProposalAccepted {
                        item: cmd.item.clone(),
                        p: cmd.p,
                        ruling,
                    },
                    WorkRecord::RulingCommitted {
                        edges: prop.edges.clone(),
                        item: cmd.item.clone(),
                        n: ruling,
                        title: prop.title.clone(),
                        text: prop.text.clone(),
                        supersedes: None,
                        from_proposal: Some(cmd.p),
                        expected_version: f.version,
                        affects: Vec::new(),
                    },
                    note(DecideOutcome::Committed {
                        ruling,
                        person: person.clone(),
                    }),
                ]
            }
            Verdict::Seen | Verdict::Full | Verdict::Closed => Vec::new(),
        }
    }

    /// Who owns the challenge `code` for `login`, when it can still be
    /// proven by a comment written at `created_ms` and read at `now_ms`.
    #[allow(clippy::too_many_arguments)]
    pub fn prove_login(
        &self,
        source: &str,
        user_id: u64,
        login: &str,
        code: &str,
        created_ms: u64,
        edited: bool,
        now_ms: u64,
    ) -> Option<Key> {
        if self.login_map(source, user_id).is_some() || edited {
            return None;
        }
        let digest = challenge_digest(code);
        self.login_challenges
            .iter()
            .find(|c| c.source == source && c.login == login && c.digest == digest)
            // The comment must come after the challenge, and the proof before it expires.
            .filter(|c| {
                created_ms > c.at_ms
                    && created_ms <= now_ms.saturating_add(MAX_SKEW_MS)
                    && now_ms.saturating_sub(c.at_ms) <= LOGIN_CHALLENGE_TTL_MS
            })
            .map(|c| c.person.clone())
    }

    /// Folds a login or `/decide` record.
    pub(super) fn decide_step(&mut self, offset: u64, rec: &WorkLogged) -> Result<(), Reject> {
        match &rec.record {
            WorkRecord::LoginChallenge {
                source,
                login,
                digest,
            } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                source_ok(source)?;
                if !login_ok(login) || digest.len() != 64 || !is_hex(digest) {
                    return Err(Reject::BadSpec);
                }
                // A person's newer challenge for the same login replaces the older.
                let mine = |c: &LoginChallengeNote| c.person == rec.by;
                let same =
                    |c: &LoginChallengeNote| mine(c) && c.source == *source && c.login == *login;
                let others = self
                    .login_challenges
                    .iter()
                    .filter(|c| !same(c))
                    .collect::<Vec<_>>();
                if others.iter().filter(|c| mine(c)).count() >= MAX_CHALLENGES_PER_PERSON
                    || others.len() >= MAX_CHALLENGES
                {
                    return Err(Reject::LimitReached);
                }
                self.login_challenges.retain(|c| !same(c));
                self.login_challenges.push(LoginChallengeNote {
                    source: source.clone(),
                    login: login.clone(),
                    person: rec.by.clone(),
                    digest: digest.clone(),
                    at_ms: rec.at_ms,
                });
            }
            WorkRecord::LoginMapped {
                source,
                user_id,
                login,
                person,
                proof,
            } => {
                source_ok(source)?;
                if !login_ok(login) || *user_id == 0 {
                    return Err(Reject::BadSpec);
                }
                match (rec.actor, proof) {
                    // An org admin vouches. The route checks the caller; the
                    // generic records route lets only an org admin write it.
                    (Actor::Person, None) => {}
                    // Ingest relayed the comment that carried the code; the
                    // challenge must be this person's, for this login, in time.
                    (Actor::Tracker, Some(comment)) => {
                        if comment.is_empty() || comment.len() > 20 {
                            return Err(Reject::BadSpec);
                        }
                        let live = self.login_challenges.iter().any(|c| {
                            c.source == *source
                                && c.login == *login
                                && c.person == *person
                                && rec.at_ms.saturating_sub(c.at_ms) <= LOGIN_CHALLENGE_TTL_MS
                        });
                        if !live {
                            return Err(Reject::NotProven);
                        }
                    }
                    _ => return Err(Reject::ActorNotAllowed),
                }
                if self.login_map(source, *user_id).is_some() {
                    return Err(Reject::Duplicate);
                }
                if self.logins.len() >= MAX_LOGINS
                    || self.logins.iter().filter(|m| m.person == *person).count()
                        >= MAX_LOGINS_PER_PERSON
                {
                    return Err(Reject::LimitReached);
                }
                self.login_challenges
                    .retain(|c| !(c.source == *source && c.login == *login));
                self.logins.push(LoginMap {
                    source: source.clone(),
                    user_id: *user_id,
                    login: login.clone(),
                    person: person.clone(),
                    by: rec.by.clone(),
                    at: offset,
                    at_ms: rec.at_ms,
                    proof: proof.clone(),
                });
            }
            WorkRecord::LoginUnmapped { source, user_id } => {
                if rec.actor != Actor::Person {
                    return Err(Reject::ActorNotAllowed);
                }
                let Some(i) = self
                    .logins
                    .iter()
                    .position(|m| m.source == *source && m.user_id == *user_id)
                else {
                    return Err(Reject::NoChange);
                };
                self.logins.remove(i);
            }
            WorkRecord::DecideHandled {
                item,
                comment,
                user_id,
                login,
                p,
                digest,
                created_ms,
                edited,
                outcome,
            } => {
                if rec.actor != Actor::Tracker {
                    return Err(Reject::ActorNotAllowed);
                }
                self.decide_handled(
                    offset,
                    rec,
                    item,
                    comment,
                    *user_id,
                    login,
                    *p,
                    digest,
                    *created_ms,
                    *edited,
                    outcome,
                )?;
            }
            _ => return Err(Reject::NotAFeature),
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn decide_handled(
        &mut self,
        offset: u64,
        rec: &WorkLogged,
        item: &ItemId,
        comment: &str,
        user_id: u64,
        login: &str,
        p: u32,
        digest: &str,
        created_ms: u64,
        edited: bool,
        outcome: &DecideOutcome,
    ) -> Result<(), Reject> {
        let f = self.features.get(item).ok_or(Reject::NotAFeature)?;
        let target = self
            .items
            .get(item)
            .and_then(|i| i.target.as_ref())
            .ok_or(Reject::NotAFeature)?;
        if f.closed.is_some() {
            return Err(Reject::FeatureClosed);
        }
        if comment.is_empty()
            || comment.len() > 20
            || !comment.bytes().all(|b| b.is_ascii_digit())
            || user_id == 0
            || !login_ok(login)
            || digest.len() > 64
            || !is_hex(digest)
        {
            return Err(Reject::BadSpec);
        }
        if f.decides.iter().any(|d| d.comment == comment) {
            return Err(Reject::Duplicate);
        }
        let mapped = self.login_map(&target.source, user_id);
        let window = Window::of(f, user_id, rec.at_ms);
        let capped = window.capped(mapped.is_none());
        // The person a note names is the one the account maps to, never another.
        match (outcome, mapped) {
            // A cap note is only true when a cap is reached, and has its own room.
            (
                DecideOutcome::Refused {
                    why: DecideWhy::RateLimited,
                    person,
                },
                m,
            ) if person.as_ref() == m.map(|m| &m.person) => {
                if !capped {
                    return Err(Reject::NotProven);
                }
                if !window.room_for_cap_note(created_ms, rec.at_ms) {
                    return Err(Reject::LimitReached);
                }
            }
            (
                DecideOutcome::Refused {
                    why: DecideWhy::Unmapped,
                    person: None,
                },
                None,
            ) => {
                if capped {
                    return Err(Reject::LimitReached);
                }
            }
            (DecideOutcome::Refused { why, person }, Some(m))
                if *why != DecideWhy::Unmapped && person.as_ref() == Some(&m.person) =>
            {
                if capped {
                    return Err(Reject::LimitReached);
                }
            }
            (DecideOutcome::Committed { ruling, person }, Some(m)) if *person == m.person => {
                // Everything that can be read back from the log is read back, so
                // a record the tracker's own check never saw cannot claim a commit.
                let prop = f.proposal(p).ok_or(Reject::NotProven)?;
                let r = f.ruling(*ruling).ok_or(Reject::NotProven)?;
                let ok = r.from_proposal == Some(p)
                    && r.by == m.person
                    && r.title == prop.title
                    && r.text == prop.text
                    && !edited
                    && created_ms >= m.at_ms
                    && created_ms > prop.at_ms
                    && Self::digest_names(digest, &prop.title, &prop.text)
                    && prop.source_change.is_none()
                    && matches!(prop.state, super::ProposalState::Accepted { ruling: n } if n == *ruling)
                    && r.via.is_none();
                if !ok {
                    return Err(Reject::NotProven);
                }
            }
            _ => return Err(Reject::NotProven),
        }
        let f = self.features.get_mut(item).ok_or(Reject::NotAFeature)?;
        if let DecideOutcome::Committed { ruling, .. } = outcome
            && let Some(r) = usize::try_from(*ruling)
                .ok()
                .and_then(|n| n.checked_sub(1))
                .and_then(|i| f.rulings.get_mut(i))
        {
            r.via = Some(comment.to_owned());
        }
        f.decides.push(DecideNote {
            comment: comment.to_owned(),
            user_id,
            login: login.to_owned(),
            p,
            outcome: outcome.clone(),
            at: offset,
            at_ms: rec.at_ms,
        });
        Ok(())
    }
}
