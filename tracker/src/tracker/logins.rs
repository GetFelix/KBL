//! The upstream login mapping and `/decide`
//! (docs/design/feature-spaces.md#upstream). A person starts a challenge and
//! the login proves it upstream; ingest only relays the comment. For a
//! command the tracker reads the mapping and the proposal from the fold and
//! the decider grant from the org log at the moment of the call.

use kbl_core::names::Key;
use kbl_core::work::{Actor, LOGIN_CHALLENGE_TTL_MS, Target, WorkRecord};
use kbl_core::work_fold::{DecideCmd, Feature, Verdict, challenge_digest};
use serde_json::{Value, json};

use super::*;

fn refused(why: &str) -> Error {
    Error::Refused { why: why.into() }
}

/// The wire form of a verdict that wrote nothing, or a note.
fn answer(verdict: &Verdict, ruling: Option<u32>) -> Value {
    match verdict {
        Verdict::Seen => json!({ "outcome": "seen" }),
        Verdict::Full => json!({ "outcome": "full" }),
        Verdict::Closed => json!({ "outcome": "closed" }),
        Verdict::Refuse { why, person } => {
            json!({ "outcome": "refused", "why": why, "person": person })
        }
        Verdict::Commit { person } => {
            json!({ "outcome": "committed", "ruling": ruling, "person": person })
        }
    }
}

/// A fresh code for a challenge: 128 random bits, in hex.
fn new_code() -> Result<String, Error> {
    use std::fmt::Write as _;
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|e| Error::Unavailable(format!("drawing a code: {e}")))?;
    Ok(bytes.iter().fold(String::new(), |mut s, b| {
        let _ = write!(s, "{b:02x}");
        s
    }))
}

/// Lower case, the form the fold keeps.
fn norm(login: &str) -> String {
    login.to_ascii_lowercase()
}

/// How a removal names the mapping.
#[derive(Clone, Copy)]
pub(crate) enum Account<'a> {
    Id(u64),
    Login(&'a str),
}

impl<B: Broker> Tracker<B> {
    /// A person asks to prove that they own `login` on `source`. The code is
    /// returned once and kept only as its hash: the login must post it upstream.
    pub(crate) async fn login_challenge(
        &self,
        person: Key,
        source: String,
        login: &str,
    ) -> Result<Value, Error> {
        let code = new_code()?;
        let login = norm(login);
        let record = WorkRecord::LoginChallenge {
            source: source.clone(),
            login: login.clone(),
            digest: challenge_digest(&code),
        };
        self.person_record(person, record).await?;
        Ok(json!({
            "source": source,
            "login": login,
            "code": code,
            "expires_in_ms": LOGIN_CHALLENGE_TTL_MS,
        }))
    }

    /// An org admin maps upstream account `user_id` (shown as `login`) to
    /// `person` without a proof. The id is what is matched, so the admin names it.
    pub(crate) async fn login_vouch(
        &self,
        admin: Key,
        person: Key,
        source: String,
        user_id: u64,
        login: &str,
    ) -> Result<Value, Error> {
        let record = WorkRecord::LoginMapped {
            source,
            user_id,
            login: norm(login),
            person,
            proof: None,
        };
        self.person_record(admin, record).await
    }

    /// Removes a mapping, named by account id or by the login it shows. Its
    /// person, or an org admin (`admin`), may; nobody else, so a person cannot
    /// unmap someone else's account. A login two mappings show names none.
    pub(crate) async fn login_remove(
        &self,
        by: Key,
        admin: bool,
        source: String,
        who: Account<'_>,
    ) -> Result<Value, Error> {
        self.begin().await?;
        let offset = {
            let mut core = self.0.core.lock().await;
            let mut found = core.state.logins.iter().filter(|m| {
                m.source == source
                    && match who {
                        Account::Id(id) => m.user_id == id,
                        Account::Login(l) => m.login == norm(l),
                    }
            });
            let (Some(m), None) = (found.next(), found.next()) else {
                return Err(refused("no_change"));
            };
            let user_id = m.user_id;
            if !admin && m.person != by {
                return Err(Error::Forbidden {
                    why: "person_or_org_admin_required".into(),
                });
            }
            let record = WorkRecord::LoginUnmapped { source, user_id };
            self.append(&mut core, Actor::Person, by, record).await?
        };
        self.sync_ready().await;
        Ok(json!({ "kind": "login_unmapped", "offset": offset }))
    }

    /// The mappings, and the caller's own pending challenges without codes.
    pub(crate) async fn logins_list(&self, me: &Key) -> Result<Value, Error> {
        self.begin().await?;
        let core = self.0.core.lock().await;
        let pending: Vec<Value> = (core.state.login_challenges.iter())
            .filter(|c| c.person == *me)
            .map(|c| json!({ "source": c.source, "login": c.login, "at_ms": c.at_ms }))
            .collect();
        Ok(json!({ "logins": core.state.logins, "pending": pending }))
    }

    /// Ingest read `login`'s comment `comment` on a feature's issue with a
    /// challenge's code in it. Maps the login to the person who made the
    /// challenge, if the code is theirs, live, and the comment is newer.
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn ingest_prove_login(
        &self,
        by: Key,
        tied: Option<&str>,
        closed: Option<&Shut>,
        source: String,
        user_id: u64,
        login: &str,
        code: &str,
        comment: String,
        created_ms: u64,
        edited: bool,
    ) -> Result<Value, Error> {
        if tied.is_some_and(|t| t != source)
            || closed.is_some_and(|c| c.team_bound() && !c.has_vendor(&source))
        {
            return Err(refused("wrong_source"));
        }
        let login = norm(login);
        self.begin().await?;
        let mapped = {
            let mut core = self.0.core.lock().await;
            let Some(person) = core.state.prove_login(
                &source,
                user_id,
                &login,
                code,
                created_ms,
                edited,
                now_ms(),
            ) else {
                return Err(refused("not_proven"));
            };
            let record = WorkRecord::LoginMapped {
                source,
                user_id,
                login,
                person: person.clone(),
                proof: Some(comment),
            };
            self.append(&mut core, Actor::Tracker, by, record).await?;
            person
        };
        self.sync_ready().await;
        Ok(json!({ "outcome": "mapped", "person": mapped }))
    }

    /// Ingest relays a `/decide` comment. The mapping, the proposal and every
    /// time and digest are read from the fold, and `may` says whether the
    /// mapped person holds the decider grant for the feature's repo now.
    /// Nothing in `cmd` but the comment's own facts is believed.
    pub(crate) async fn ingest_decide(
        &self,
        by: Key,
        tied: Option<&str>,
        closed: Option<&Shut>,
        mut cmd: DecideCmd,
        may: impl FnOnce(&Key, &Feature, Option<&Target>) -> bool,
    ) -> Result<Value, Error> {
        cmd.login = norm(&cmd.login);
        self.begin().await?;
        let done = {
            let mut core = self.0.core.lock().await;
            let Some(f) = core.state.features.get(&cmd.item) else {
                return Err(refused("not_a_feature"));
            };
            let target = core
                .state
                .items
                .get(&cmd.item)
                .and_then(|i| i.target.as_ref());
            if let Some(t) = target {
                if tied.is_some_and(|s| s != t.source) {
                    return Err(refused("wrong_source"));
                }
                if closed.is_some_and(|c| !c.has_target(&t.source, &t.repo)) {
                    return Err(refused("source_closed"));
                }
            } else if closed.is_some_and(Shut::team_bound) {
                return Err(refused("source_closed"));
            }
            let verdict = core
                .state
                .decide_verdict(&cmd, now_ms(), |p| may(p, f, target));
            let records = core.state.decide_records(&cmd, &verdict);
            let mut ruling = None;
            match (&verdict, records.as_slice()) {
                (Verdict::Commit { person }, [_, WorkRecord::RulingCommitted { n, .. }, _]) => {
                    ruling = Some(*n);
                    let p = cmd.p;
                    let mut records = records.clone();
                    let note = records.pop().expect("a commit writes a note");
                    self.append_accept(
                        &mut core,
                        person.clone(),
                        &cmd.item,
                        p,
                        records,
                        Some((by, note)),
                    )
                    .await?;
                }
                (_, [note]) => {
                    self.append(&mut core, Actor::Tracker, by, note.clone())
                        .await?;
                }
                _ => {}
            }
            answer(&verdict, ruling)
        };
        self.sync_ready().await;
        Ok(done)
    }
}
