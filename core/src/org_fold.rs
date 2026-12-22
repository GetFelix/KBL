//! The fold of `org.events`: the tables the tracker serves teams from.
//!
//! One function decides whether a record is acceptable: [`OrgState::check`].
//! The tracker calls it before it appends, so a refused call writes nothing,
//! and [`OrgState::apply`] calls it again on replay, so a log folds to the
//! state its writer saw. A record the check refuses is skipped, never half
//! applied. The check covers what the log itself can say (a name is unique,
//! a team exists, the last admin stays). Who may ask is the tracker's check on
//! the caller's role, made before this one.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use serde_json::Value;

use crate::names::{Key, is_valid_key};
use crate::org::{
    Access, ConnectionApp, MAX_AGENTS_PER_TEAM, MAX_CONNECT_RECORD_BYTES, MAX_CONNECTION_SOURCES,
    MAX_CONNECTIONS_PER_TEAM, MAX_GRANT_AGENTS, MAX_GRANTS_PER_TEAM, MAX_INGEST_PER_TEAM,
    MAX_KEYS_PER_GROUP, MAX_LABEL_BYTES, MAX_ROLE_REPOS, MAX_RULES_RECORD_BYTES,
    MAX_SOURCES_PER_RECORD, MAX_TEMPLATES_PER_TEAM, ORG_FORMAT, ORG_FORMAT_V1, OrgLogged,
    OrgRecord, Role, SourceRules, TeamName, TokenHash,
};

#[cfg(test)]
mod tests;

/// Whether a record that passed [`OrgState::check`] changes anything. A record
/// that repeats what the log already says is accepted and changes nothing, so
/// a retried call answers `created: false`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Applied {
    Changed,
    Unchanged,
}

/// Why a record was refused. `why` is the short code a route answers with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OrgRefusal {
    UnknownTeam,
    UnknownPerson,
    /// A decider grant for someone who is not a member of the team.
    NotMember,
    UnknownAgent,
    NameTaken,
    TokenInUse,
    SubjectTaken,
    SourceOwned,
    UnknownSource,
    BadLabel,
    RoleScope,
    LastAdmin,
    LastOrgAdmin,
    OwnGrant,
    TooMany,
    /// Stamped above the log's format, below its kind's, or a raise that
    /// does not go up.
    Format,
    /// A source another connection of the team already serves.
    SourceServed,
    BadBudget,
    /// A secret reference other than `none` or `file:<name>`, or a rotation
    /// that does not move the version on.
    BadSecret,
    /// Rules that do not parse or fail ingest's checks for the source's vendor.
    BadRules,
    /// A rule that writes back to a source proven read only.
    ReadOnly,
    UnknownTemplate,
    UnknownConnection,
    /// A connection that still serves a source.
    ConnectionInUse,
    /// A record over its size cap.
    TooBig,
    /// A worker key whose id is not its public key's, or a group past
    /// [`MAX_KEYS_PER_GROUP`].
    BadKey,
}

impl OrgRefusal {
    pub fn why(&self) -> &'static str {
        match self {
            OrgRefusal::UnknownTeam => "unknown_team",
            OrgRefusal::UnknownPerson => "unknown_person",
            OrgRefusal::NotMember => "not_member",
            OrgRefusal::UnknownAgent => "unknown_agent",
            OrgRefusal::NameTaken => "name_taken",
            OrgRefusal::TokenInUse => "token_in_use",
            OrgRefusal::SubjectTaken => "subject_taken",
            OrgRefusal::SourceOwned => "source_owned",
            OrgRefusal::UnknownSource => "unknown_source",
            OrgRefusal::BadLabel => "bad_label",
            OrgRefusal::RoleScope => "role_scope",
            OrgRefusal::LastAdmin => "last_admin",
            OrgRefusal::LastOrgAdmin => "last_org_admin",
            OrgRefusal::OwnGrant => "own_grant",
            OrgRefusal::TooMany => "too_many",
            OrgRefusal::Format => "format",
            OrgRefusal::SourceServed => "source_served",
            OrgRefusal::BadBudget => "bad_budget",
            OrgRefusal::BadSecret => "bad_secret",
            OrgRefusal::BadRules => "bad_rules",
            OrgRefusal::ReadOnly => "read_only",
            OrgRefusal::UnknownTemplate => "unknown_template",
            OrgRefusal::UnknownConnection => "unknown_connection",
            OrgRefusal::ConnectionInUse => "connection_in_use",
            OrgRefusal::TooBig => "too_big",
            OrgRefusal::BadKey => "bad_key",
        }
    }
}

impl fmt::Display for OrgRefusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.why())
    }
}

impl std::error::Error for OrgRefusal {}

/// Whose token it is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Principal {
    Person(Key),
    Agent { team: TeamName, agent: Key },
    Ingest { team: TeamName, name: Key },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Team {
    pub display_name: Option<String>,
    pub adopted: bool,
    pub created_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Person {
    pub token: TokenHash,
    pub subject: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Member {
    pub role: Role,
    /// Empty is every source of the team.
    pub repos: Vec<String>,
    pub granted_by: Key,
}

/// A person's decider grant in a team, held beside their member role.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DeciderGrant {
    /// Empty is every source of the team.
    pub repos: Vec<String>,
    pub granted_by: Key,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Agent {
    pub token: TokenHash,
    pub added_by: Key,
    pub revoked: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Grant {
    /// The team whose Triage the grant opens.
    pub team: TeamName,
    pub from_team: TeamName,
    /// Empty is every agent of `from_team`.
    pub agents: Vec<Key>,
    /// Empty is every source of `team`.
    pub repos: Vec<String>,
    pub max_pending: Option<u32>,
}

/// The org as the log built it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Connection {
    pub vendor: String,
    pub group: Key,
    pub pool: Key,
    pub sources: Vec<String>,
    /// `none` or `file:<name>`; None for a connection set before format 3.
    pub secret: Option<String>,
    /// Moves on with each `connection_rotated`, so workers read the secret again.
    pub secret_version: u64,
    /// The GitHub App its workers act as; the secret is then its private key.
    pub app: Option<ConnectionApp>,
}

/// A source connected with `sources_connected`: its connection, level,
/// rules as saved, and whether it is paused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectedSource {
    pub team: TeamName,
    pub connection: Key,
    pub level: Access,
    pub rules: SourceRules,
    pub paused: bool,
    /// When its rules or pause last changed.
    pub changed_ms: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Budget {
    pub per_hour: u64,
    pub kept_back: u64,
    pub wake_cap: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OrgState {
    /// The log's format: 1 until a `format_raised`.
    format: u32,
    connections: BTreeMap<(TeamName, Key), Connection>,
    budgets: BTreeMap<Key, Budget>,
    teams: BTreeMap<TeamName, Team>,
    people: BTreeMap<Key, Person>,
    org_admins: BTreeSet<Key>,
    members: BTreeMap<(TeamName, Key), Member>,
    deciders: BTreeMap<(TeamName, Key), DeciderGrant>,
    agents: BTreeMap<(TeamName, Key), Agent>,
    ingest: BTreeMap<(TeamName, Key), TokenHash>,
    sources: BTreeMap<String, TeamName>,
    grants: Vec<Grant>,
    connected: BTreeMap<String, ConnectedSource>,
    templates: BTreeMap<(TeamName, Key), Vec<Value>>,
    /// Sources a team removed, until it or another team adds them again.
    removed: BTreeMap<String, TeamName>,
    /// Each worker group's active keys: key id to the public key in base64.
    keys: BTreeMap<(TeamName, Key), BTreeMap<Key, String>>,
}

/// The state after every record of `log` that the check accepts.
impl Default for OrgState {
    fn default() -> Self {
        Self {
            format: ORG_FORMAT_V1,
            connections: BTreeMap::new(),
            budgets: BTreeMap::new(),
            teams: BTreeMap::new(),
            people: BTreeMap::new(),
            org_admins: BTreeSet::new(),
            members: BTreeMap::new(),
            deciders: BTreeMap::new(),
            agents: BTreeMap::new(),
            ingest: BTreeMap::new(),
            sources: BTreeMap::new(),
            grants: Vec::new(),
            connected: BTreeMap::new(),
            templates: BTreeMap::new(),
            removed: BTreeMap::new(),
            keys: BTreeMap::new(),
        }
    }
}

pub fn fold<'a>(log: impl IntoIterator<Item = &'a OrgLogged>) -> OrgState {
    let mut state = OrgState::default();
    for logged in log {
        let _ = state.apply(logged);
    }
    state
}

impl OrgState {
    pub fn teams(&self) -> impl Iterator<Item = (&TeamName, &Team)> {
        self.teams.iter()
    }

    pub fn has_team(&self, team: &TeamName) -> bool {
        self.teams.contains_key(team)
    }

    pub fn person(&self, person: &Key) -> Option<&Person> {
        self.people.get(person)
    }

    pub fn is_org_admin(&self, person: &Key) -> bool {
        self.org_admins.contains(person)
    }

    pub fn member(&self, team: &TeamName, person: &Key) -> Option<&Member> {
        self.members.get(&(team.clone(), person.clone()))
    }

    /// The person's decider grant in `team`, if they are still a member.
    pub fn decider_in(&self, team: &TeamName, person: &Key) -> Option<&DeciderGrant> {
        self.member(team, person)?;
        self.deciders.get(&(team.clone(), person.clone()))
    }

    /// The person's role in `team`. An org admin is an admin of every team.
    pub fn role_in(&self, team: &TeamName, person: &Key) -> Option<Role> {
        if !self.has_team(team) {
            None
        } else if self.is_org_admin(person) {
            Some(Role::OrgAdmin)
        } else {
            self.member(team, person).map(|m| m.role)
        }
    }

    /// The teams a person belongs to and their role in each. An org admin
    /// sees every team.
    pub fn teams_of(&self, person: &Key) -> Vec<(TeamName, Role)> {
        self.teams
            .keys()
            .filter_map(|t| self.role_in(t, person).map(|r| (t.clone(), r)))
            .collect()
    }

    pub fn agent(&self, team: &TeamName, agent: &Key) -> Option<&Agent> {
        self.agents.get(&(team.clone(), agent.clone()))
    }

    /// The team that owns `source`.
    /// Every agent of `team`, revoked ones too, by name.
    pub fn agents_in<'a>(
        &'a self,
        team: &'a TeamName,
    ) -> impl Iterator<Item = (&'a Key, &'a Agent)> {
        self.agents
            .iter()
            .filter(move |((t, _), _)| t == team)
            .map(|((_, a), agent)| (a, agent))
    }

    pub fn source_owner(&self, source: &str) -> Option<&TeamName> {
        self.sources.get(source)
    }

    pub fn grants(&self) -> &[Grant] {
        &self.grants
    }

    /// The log's format.
    pub fn format(&self) -> u32 {
        self.format
    }

    /// Every source one of `team`'s connections serves, the ones workers
    /// lease, by its id in lower case.
    pub fn leased_sources(&self, team: &TeamName) -> BTreeMap<String, String> {
        self.connections
            .iter()
            .filter(|((t, _), _)| t == team)
            .flat_map(|(_, c)| &c.sources)
            .map(|s| (s.to_ascii_lowercase(), s.clone()))
            .collect()
    }

    /// The team's connection that worker group `group` serves, by name.
    pub fn connection_of_group(&self, team: &TeamName, group: &Key) -> Option<(&Key, &Connection)> {
        self.connections
            .iter()
            .find(|((t, _), c)| t == team && c.group == *group)
            .map(|((_, name), c)| (name, c))
    }

    /// Whether one of `team`'s connections spends `pool`. A token tied to a
    /// vendor counts only that vendor's connections.
    pub fn team_spends_pool(&self, team: &TeamName, pool: &Key, tied: Option<&str>) -> bool {
        self.connections
            .iter()
            .any(|((t, _), c)| t == team && c.pool == *pool && tied.is_none_or(|v| v == c.vendor))
    }

    /// How many sources every connection spending `pool` serves, across teams.
    pub fn pool_sources(&self, pool: &Key) -> usize {
        self.connections
            .values()
            .filter(|c| c.pool == *pool)
            .map(|c| c.sources.len())
            .sum()
    }

    pub fn budget(&self, pool: &Key) -> Option<Budget> {
        self.budgets.get(pool).copied()
    }

    /// The worker group's active keys, by id, each with its public key in base64.
    pub fn group_keys<'a>(
        &'a self,
        team: &TeamName,
        group: &Key,
    ) -> impl Iterator<Item = (&'a Key, &'a String)> {
        self.keys
            .get(&(team.clone(), group.clone()))
            .into_iter()
            .flatten()
    }

    /// The team's connections, by name.
    pub fn connections_in<'a>(
        &'a self,
        team: &'a TeamName,
    ) -> impl Iterator<Item = (&'a Key, &'a Connection)> {
        self.connections
            .iter()
            .filter(move |((t, _), _)| t == team)
            .map(|((_, name), c)| (name, c))
    }

    pub fn connection(&self, team: &TeamName, name: &Key) -> Option<&Connection> {
        self.connections.get(&(team.clone(), name.clone()))
    }

    /// The source's settings, if a team connected it.
    pub fn connected(&self, source: &str) -> Option<&ConnectedSource> {
        self.connected.get(source)
    }

    /// The team's connected sources in id order, from just after `after`.
    pub fn connected_in<'a>(
        &'a self,
        team: &'a TeamName,
        after: Option<&str>,
    ) -> impl Iterator<Item = (&'a String, &'a ConnectedSource)> {
        use std::ops::Bound::{Excluded, Unbounded};
        let from = after.map_or(Unbounded, |a| Excluded(a.to_owned()));
        self.connected
            .range::<String, _>((from, Unbounded))
            .filter(move |(_, c)| c.team == *team)
    }

    /// Whether any source of the team is connected, which makes the team's
    /// rules tracker-managed.
    pub fn has_connected(&self, team: &TeamName) -> bool {
        self.connected.values().any(|c| c.team == *team)
    }

    pub fn template(&self, team: &TeamName, name: &Key) -> Option<&[Value]> {
        self.templates
            .get(&(team.clone(), name.clone()))
            .map(Vec::as_slice)
    }

    /// The team's rule templates in name order, from just after `after`.
    pub fn templates_in<'a>(
        &'a self,
        team: &'a TeamName,
        after: Option<&'a Key>,
    ) -> impl Iterator<Item = (&'a Key, &'a [Value])> {
        self.templates
            .iter()
            .filter(move |((t, n), _)| t == team && after.is_none_or(|a| n > a))
            .map(|((_, n), r)| (n, r.as_slice()))
    }

    /// Whether `team` removed `source` and nobody has added it since.
    pub fn is_removed(&self, team: &TeamName, source: &str) -> bool {
        self.removed.get(source) == Some(team)
    }

    /// The connected source's rules as ingest reads them: the template
    /// resolved, overrides set, `repo` the source's own, and each name
    /// suffixed `@repo` so rules of many sources on one worker stay apart.
    pub fn effective_rules(&self, source: &str) -> Option<Vec<Value>> {
        let c = self.connected.get(source)?;
        let vendor = &self.connection(&c.team, &c.connection)?.vendor;
        self.resolve(&c.team, source, vendor, &c.rules, None)
            .ok()
            .map(|(v, _)| v)
    }

    /// A connected source's rules as ingest would read them with `choice`
    /// in place of its saved rules, checked as a `rules_set` would be. A
    /// dry run of a draft runs these.
    pub fn draft_rules(&self, source: &str, choice: &SourceRules) -> Result<Vec<Value>, String> {
        let c = self
            .connected
            .get(source)
            .ok_or_else(|| format!("{source} is not a connected source"))?;
        let vendor = &self
            .connection(&c.team, &c.connection)
            .ok_or_else(|| format!("no connection {} in team {}", c.connection, c.team))?
            .vendor;
        self.check_choice(&c.team, source, vendor, c.level, choice, None)
            .map_err(|(_, why)| why)?;
        self.resolve(&c.team, source, vendor, choice, None)
            .map(|(v, _)| v)
            .map_err(|(_, why)| why)
    }

    /// Why the fold would refuse these rules for `source` on `team`'s
    /// `connection` at `level`, in words a person can act on; none when
    /// it would take them. The tracker answers with it before it writes.
    pub fn explain_rules(
        &self,
        team: &TeamName,
        connection: &Key,
        source: &str,
        level: Access,
        choice: &SourceRules,
    ) -> Option<String> {
        let Some(c) = self.connection(team, connection) else {
            return Some(format!("no connection {connection} in team {team}"));
        };
        self.check_choice(team, source, &c.vendor, level, choice, None)
            .err()
            .map(|(_, why)| why)
    }

    /// Why the fold would refuse `rules` as `team`'s template `name`: the
    /// list itself, or a connected source naming it that would not pass.
    pub fn explain_template(&self, team: &TeamName, name: &Key, rules: &[Value]) -> Option<String> {
        if let Err(why) = crate::intake::check_template(rules) {
            return Some(why);
        }
        for (s, cs) in &self.connected {
            if cs.team != *team || cs.rules.template.as_ref() != Some(name) {
                continue;
            }
            let Some(c) = self.connection(team, &cs.connection) else {
                continue;
            };
            if let Err((_, why)) =
                self.check_choice(team, s, &c.vendor, cs.level, &cs.rules, Some((name, rules)))
            {
                return Some(format!("source {s} names this template: {why}"));
            }
        }
        None
    }

    /// Source ids, in lower case, whose upstream records `team` may not
    /// write: each source another team owns, and each this team removed.
    pub fn closed_to(&self, team: &TeamName) -> BTreeSet<String> {
        let foreign = self.sources.iter().filter(|(_, t)| *t != team);
        let removed = self.removed.iter().filter(|(_, t)| *t == team);
        foreign
            .chain(removed)
            .map(|(s, _)| s.to_ascii_lowercase())
            .collect()
    }

    /// Source ids, in lower case, that are `team`'s: all an ingest token bound
    /// to the team may reach. [`Self::closed_to`] leaves an unowned source
    /// open, which only a token-file worker gets.
    pub fn owned_by(&self, team: &TeamName) -> BTreeSet<String> {
        let own = self.sources.iter().filter(|(_, t)| *t == team);
        own.map(|(s, _)| s.to_ascii_lowercase()).collect()
    }

    /// The connection's sources that are not paused: the ones its workers
    /// lease and poll.
    pub fn active_sources(&self, c: &Connection) -> Vec<String> {
        c.sources
            .iter()
            .filter(|s| !self.connected.get(s.as_str()).is_some_and(|cs| cs.paused))
            .cloned()
            .collect()
    }

    /// A source's rules resolved, or why they cannot be. `template` stands in
    /// for the saved template of that name, to check a change to it.
    fn resolve(
        &self,
        team: &TeamName,
        source: &str,
        vendor: &str,
        choice: &SourceRules,
        template: Option<(&Key, &[Value])>,
    ) -> Result<(Vec<Value>, Vec<crate::intake::Rule>), (OrgRefusal, String)> {
        let base = match &choice.template {
            None => None,
            Some(name) => match template {
                Some((t, rules)) if t == name => Some(rules),
                _ => Some(self.template(team, name).ok_or_else(|| {
                    (
                        OrgRefusal::UnknownTemplate,
                        format!("no rule template {name} in team {team}"),
                    )
                })?),
            },
        };
        crate::intake::resolve_rules(vendor, source, base, &choice.overrides, &choice.rules)
            .map_err(|why| (OrgRefusal::BadRules, why))
    }

    /// A source's rules resolved and checked as ingest would check them,
    /// against its vendor and its proven level.
    fn check_choice(
        &self,
        team: &TeamName,
        source: &str,
        vendor: &str,
        level: Access,
        choice: &SourceRules,
        template: Option<(&Key, &[Value])>,
    ) -> Result<(), (OrgRefusal, String)> {
        let (_, rules) = self.resolve(team, source, vendor, choice, template)?;
        if level == Access::Read
            && let Some(why) = crate::intake::read_only_problem(&rules)
        {
            return Err((OrgRefusal::ReadOnly, why));
        }
        Ok(())
    }

    /// Whether every listed source is connected to `team`, and the list is
    /// one batch long.
    fn batch_of(&self, team: &TeamName, sources: &[String]) -> Result<(), OrgRefusal> {
        self.need_team(team)?;
        if sources.is_empty() || sources.len() > MAX_SOURCES_PER_RECORD {
            return Err(OrgRefusal::TooMany);
        }
        Ok(())
    }

    /// Whose token `token` is. Revoked agents have none. Every table is
    /// compared whatever the answer, so the time taken says nothing about
    /// which entry matched.
    pub fn who(&self, token: &str) -> Option<Principal> {
        let hash = TokenHash::of(token);
        let mut found = None;
        for (person, p) in &self.people {
            if p.token.ct_eq(&hash) {
                found = Some(Principal::Person(person.clone()));
            }
        }
        for ((team, agent), a) in &self.agents {
            if a.token.ct_eq(&hash) && !a.revoked {
                found = Some(Principal::Agent {
                    team: team.clone(),
                    agent: agent.clone(),
                });
            }
        }
        for ((team, name), t) in &self.ingest {
            if t.ct_eq(&hash) {
                found = Some(Principal::Ingest {
                    team: team.clone(),
                    name: name.clone(),
                });
            }
        }
        found
    }

    fn token_in_use(&self, hash: &TokenHash) -> bool {
        self.people.values().any(|p| p.token == *hash)
            || self.agents.values().any(|a| a.token == *hash)
            || self.ingest.values().any(|t| t == hash)
    }

    fn admins_in(&self, team: &TeamName) -> usize {
        self.members
            .iter()
            .filter(|((t, _), m)| t == team && m.role == Role::Admin && m.repos.is_empty())
            .count()
    }

    fn owns_all(&self, team: &TeamName, repos: &[String]) -> bool {
        repos.iter().all(|r| self.sources.get(r) == Some(team))
    }

    fn need_team(&self, team: &TeamName) -> Result<(), OrgRefusal> {
        if self.has_team(team) {
            Ok(())
        } else {
            Err(OrgRefusal::UnknownTeam)
        }
    }

    /// Whether the log may take this record, and whether it would change
    /// anything. Pure: the state is not touched.
    pub fn check(&self, logged: &OrgLogged) -> Result<Applied, OrgRefusal> {
        use Applied::{Changed, Unchanged};
        if logged.v < logged.record.format() {
            return Err(OrgRefusal::Format);
        }
        if let OrgRecord::FormatRaised { to } = logged.record {
            // Never past what this build reads: a raise above it would leave the log
            // unreadable to every build that exists.
            return if to > self.format && to <= ORG_FORMAT && logged.v == to {
                Ok(Changed)
            } else {
                Err(OrgRefusal::Format)
            };
        }
        // Nothing lands that a build still allowed on the log cannot read.
        if logged.v > self.format {
            return Err(OrgRefusal::Format);
        }
        match &logged.record {
            OrgRecord::FormatRaised { .. } => Err(OrgRefusal::Format),
            OrgRecord::ConnectionSet {
                team,
                name,
                vendor,
                group,
                pool,
                sources,
                secret,
                app,
            } => {
                self.need_team(team)?;
                if !label_ok(vendor) {
                    return Err(OrgRefusal::BadLabel);
                }
                if secret.as_deref().is_some_and(|s| !secret_ok(s, name)) {
                    return Err(OrgRefusal::BadSecret);
                }
                // An App's private key is the connection's secret, so it
                // needs one, and only GitHub has Apps.
                if let Some(a) = app
                    && (vendor != "github"
                        || !a.is_valid()
                        || secret.as_deref().is_none_or(|s| s == "none"))
                {
                    return Err(OrgRefusal::BadSecret);
                }
                // The vendor tie on an ingest token trusts this field, so it
                // must name every source's own vendor.
                let prefix = format!("{vendor}:");
                if !sources.iter().all(|s| s.starts_with(&prefix)) {
                    return Err(OrgRefusal::UnknownSource);
                }
                if sources.len() > MAX_CONNECTION_SOURCES {
                    return Err(OrgRefusal::TooMany);
                }
                let mut seen = BTreeSet::new();
                if !sources.iter().all(|s| seen.insert(s)) || !self.owns_all(team, sources) {
                    return Err(OrgRefusal::UnknownSource);
                }
                // One connection per source, so one group leases it.
                let served_elsewhere = self.connections.iter().any(|((t, n), c)| {
                    t == team && n != name && c.sources.iter().any(|s| seen.contains(s))
                });
                if served_elsewhere {
                    return Err(OrgRefusal::SourceServed);
                }
                // One connection per group, so a worker's config names one.
                if self
                    .connections
                    .iter()
                    .any(|((t, n), c)| t == team && n != name && c.group == *group)
                {
                    return Err(OrgRefusal::NameTaken);
                }
                // A source connected through it stays on it until removed.
                if self
                    .connected
                    .iter()
                    .any(|(s, c)| c.team == *team && c.connection == *name && !seen.contains(s))
                {
                    return Err(OrgRefusal::ConnectionInUse);
                }
                let key = (team.clone(), name.clone());
                let next = self.next_connection(&key, vendor, group, pool, sources, secret, app);
                match self.connections.get(&key) {
                    Some(c) if *c == next => Ok(Unchanged),
                    Some(_) => Ok(Changed),
                    None if self.connections.keys().filter(|(t, _)| t == team).count()
                        >= MAX_CONNECTIONS_PER_TEAM =>
                    {
                        Err(OrgRefusal::TooMany)
                    }
                    None => Ok(Changed),
                }
            }
            OrgRecord::SourcesConnected {
                team,
                connection,
                sources,
            } => {
                self.need_team(team)?;
                if sources.is_empty() || sources.len() > MAX_SOURCES_PER_RECORD {
                    return Err(OrgRefusal::TooMany);
                }
                if record_bytes(&logged.record) > MAX_CONNECT_RECORD_BYTES {
                    return Err(OrgRefusal::TooBig);
                }
                let c = self
                    .connection(team, connection)
                    .ok_or(OrgRefusal::UnknownConnection)?;
                let mut seen = BTreeSet::new();
                let mut changed = false;
                let mut added = 0;
                for cs in sources {
                    let s = &cs.source;
                    if !label_ok(s)
                        || crate::intake::source_repo(&c.vendor, s).is_err()
                        || !seen.insert(s.as_str())
                    {
                        return Err(OrgRefusal::UnknownSource);
                    }
                    if self.source_owner(s).is_some_and(|o| o != team) {
                        return Err(OrgRefusal::SourceOwned);
                    }
                    if self.connections.iter().any(|((t, n), other)| {
                        t == team && n != connection && other.sources.contains(s)
                    }) {
                        return Err(OrgRefusal::SourceServed);
                    }
                    let choice = cs.choice();
                    match self.connected.get(s.as_str()) {
                        Some(old)
                            if old.connection == *connection
                                && old.level == cs.level
                                && old.rules == choice => {}
                        Some(_) => return Err(OrgRefusal::NameTaken),
                        None => changed = true,
                    }
                    if !c.sources.contains(s) {
                        added += 1;
                    }
                    self.check_choice(team, s, &c.vendor, cs.level, &choice, None)
                        .map_err(|(r, _)| r)?;
                }
                if c.sources.len() + added > MAX_CONNECTION_SOURCES {
                    return Err(OrgRefusal::TooMany);
                }
                Ok(if changed { Changed } else { Unchanged })
            }
            OrgRecord::RulesTemplateSet { team, name, rules } => {
                self.need_team(team)?;
                if record_bytes(&logged.record) > MAX_RULES_RECORD_BYTES {
                    return Err(OrgRefusal::TooBig);
                }
                // A template means the source that names it, never a repo of its own.
                crate::intake::check_template(rules).map_err(|_| OrgRefusal::BadRules)?;
                // Every source naming it must still pass with the new list.
                for (s, cs) in &self.connected {
                    if cs.team == *team && cs.rules.template.as_ref() == Some(name) {
                        let vendor = &self
                            .connection(team, &cs.connection)
                            .ok_or(OrgRefusal::UnknownConnection)?
                            .vendor;
                        let with = Some((name, rules.as_slice()));
                        self.check_choice(team, s, vendor, cs.level, &cs.rules, with)
                            .map_err(|(r, _)| r)?;
                    }
                }
                match self.template(team, name) {
                    Some(old) if old == rules.as_slice() => Ok(Unchanged),
                    Some(_) => Ok(Changed),
                    None if self.templates.keys().filter(|(t, _)| t == team).count()
                        >= MAX_TEMPLATES_PER_TEAM =>
                    {
                        Err(OrgRefusal::TooMany)
                    }
                    None => Ok(Changed),
                }
            }
            OrgRecord::RulesSet {
                team,
                source,
                template,
                overrides,
                rules,
            } => {
                self.need_team(team)?;
                if record_bytes(&logged.record) > MAX_RULES_RECORD_BYTES {
                    return Err(OrgRefusal::TooBig);
                }
                let cs = self
                    .connected
                    .get(source.as_str())
                    .filter(|c| c.team == *team)
                    .ok_or(OrgRefusal::UnknownSource)?;
                let vendor = &self
                    .connection(team, &cs.connection)
                    .ok_or(OrgRefusal::UnknownConnection)?
                    .vendor;
                let choice = SourceRules {
                    template: template.clone(),
                    overrides: overrides.clone(),
                    rules: rules.clone(),
                };
                self.check_choice(team, source, vendor, cs.level, &choice, None)
                    .map_err(|(r, _)| r)?;
                Ok(if cs.rules == choice {
                    Unchanged
                } else {
                    Changed
                })
            }
            OrgRecord::SourcePaused { team, sources }
            | OrgRecord::SourceResumed { team, sources } => {
                self.batch_of(team, sources)?;
                let pause = matches!(logged.record, OrgRecord::SourcePaused { .. });
                let mut changed = false;
                for s in sources {
                    let cs = self
                        .connected
                        .get(s.as_str())
                        .filter(|c| c.team == *team)
                        .ok_or(OrgRefusal::UnknownSource)?;
                    changed |= cs.paused != pause;
                }
                Ok(if changed { Changed } else { Unchanged })
            }
            OrgRecord::SourceRemoved { team, sources } => {
                self.batch_of(team, sources)?;
                let mut changed = false;
                for s in sources {
                    if self.source_owner(s) == Some(team) {
                        changed = true;
                    } else if !self.is_removed(team, s) {
                        return Err(OrgRefusal::UnknownSource);
                    }
                }
                Ok(if changed { Changed } else { Unchanged })
            }
            OrgRecord::ConnectionRotated {
                team,
                name,
                version,
            } => {
                self.need_team(team)?;
                let c = self
                    .connection(team, name)
                    .ok_or(OrgRefusal::UnknownConnection)?;
                if c.secret.as_deref().is_none_or(|s| s == "none") {
                    return Err(OrgRefusal::BadSecret);
                }
                match version.cmp(&c.secret_version) {
                    std::cmp::Ordering::Greater => Ok(Changed),
                    std::cmp::Ordering::Equal => Ok(Unchanged),
                    std::cmp::Ordering::Less => Err(OrgRefusal::BadSecret),
                }
            }
            OrgRecord::IngestKeyAdded {
                team,
                group,
                key,
                public,
            } => {
                self.need_team(team)?;
                let public = crate::sealed::PublicKey::from_base64(public)
                    .map_err(|_| OrgRefusal::BadKey)?;
                if public.id() != key.as_str() {
                    return Err(OrgRefusal::BadKey);
                }
                let keys = self.keys.get(&(team.clone(), group.clone()));
                if keys.is_some_and(|k| k.contains_key(key)) {
                    return Ok(Unchanged);
                }
                if keys.is_some_and(|k| k.len() >= MAX_KEYS_PER_GROUP) {
                    return Err(OrgRefusal::TooMany);
                }
                Ok(Changed)
            }
            OrgRecord::IngestKeyRetired { team, group, key } => {
                self.need_team(team)?;
                let held = self
                    .keys
                    .get(&(team.clone(), group.clone()))
                    .is_some_and(|k| k.contains_key(key));
                Ok(if held { Changed } else { Unchanged })
            }
            OrgRecord::ConnectionRemoved { team, name } => {
                self.need_team(team)?;
                let Some(c) = self.connection(team, name) else {
                    return Ok(Unchanged);
                };
                if !c.sources.is_empty()
                    || self
                        .connected
                        .values()
                        .any(|cs| cs.team == *team && cs.connection == *name)
                {
                    return Err(OrgRefusal::ConnectionInUse);
                }
                Ok(Changed)
            }
            OrgRecord::BudgetSet {
                pool,
                per_hour,
                kept_back,
                wake_cap,
            } => {
                if *per_hour == 0 || kept_back > per_hour || wake_cap > kept_back {
                    return Err(OrgRefusal::BadBudget);
                }
                let next = Budget {
                    per_hour: *per_hour,
                    kept_back: *kept_back,
                    wake_cap: *wake_cap,
                };
                Ok(if self.budgets.get(pool) == Some(&next) {
                    Unchanged
                } else {
                    Changed
                })
            }
            OrgRecord::TeamCreated { display_name, .. }
                if display_name.as_deref().is_some_and(|n| !label_ok(n)) =>
            {
                Err(OrgRefusal::BadLabel)
            }
            OrgRecord::TeamCreated {
                team,
                display_name,
                adopted,
            } => match self.teams.get(team) {
                None => Ok(Changed),
                Some(t) if t.display_name == *display_name && t.adopted == *adopted => {
                    Ok(Unchanged)
                }
                Some(_) => Err(OrgRefusal::NameTaken),
            },
            OrgRecord::PersonAdded {
                person,
                token_sha256,
                subject,
            } => {
                if subject.as_deref().is_some_and(|s| !label_ok(s)) {
                    return Err(OrgRefusal::BadLabel);
                }
                if let Some(existing) = self.people.get(person) {
                    return if existing.token == *token_sha256 && existing.subject == *subject {
                        Ok(Unchanged)
                    } else {
                        Err(OrgRefusal::NameTaken)
                    };
                }
                if self.token_in_use(token_sha256) {
                    return Err(OrgRefusal::TokenInUse);
                }
                if subject.is_some() && self.people.values().any(|p| p.subject == *subject) {
                    return Err(OrgRefusal::SubjectTaken);
                }
                Ok(Changed)
            }
            OrgRecord::RoleGranted {
                team,
                person,
                role,
                repos,
            } => {
                if !self.people.contains_key(person) {
                    return Err(OrgRefusal::UnknownPerson);
                }
                if repos.len() > MAX_ROLE_REPOS {
                    return Err(OrgRefusal::TooMany);
                }
                match (team, role) {
                    (None, Role::OrgAdmin) if repos.is_empty() => {
                        Ok(if self.is_org_admin(person) {
                            Unchanged
                        } else {
                            Changed
                        })
                    }
                    (Some(_), Role::Admin) if !repos.is_empty() => Err(OrgRefusal::RoleScope),
                    (Some(team), Role::Decider) => {
                        self.need_team(team)?;
                        if self.member(team, person).is_none() {
                            return Err(OrgRefusal::NotMember);
                        }
                        if !self.owns_all(team, repos) {
                            return Err(OrgRefusal::UnknownSource);
                        }
                        match self.deciders.get(&(team.clone(), person.clone())) {
                            Some(d) if d.repos == *repos => Ok(Unchanged),
                            _ => Ok(Changed),
                        }
                    }
                    (Some(team), role) if *role != Role::OrgAdmin => {
                        self.need_team(team)?;
                        if !self.owns_all(team, repos) {
                            return Err(OrgRefusal::UnknownSource);
                        }
                        match self.member(team, person) {
                            Some(m) if m.role == *role && m.repos == *repos => Ok(Unchanged),
                            Some(m)
                                if m.role == Role::Admin
                                    && m.repos.is_empty()
                                    && (*role != Role::Admin || !repos.is_empty())
                                    && self.admins_in(team) == 1 =>
                            {
                                Err(OrgRefusal::LastAdmin)
                            }
                            _ => Ok(Changed),
                        }
                    }
                    _ => Err(OrgRefusal::RoleScope),
                }
            }
            OrgRecord::RoleRevoked {
                team: Some(team),
                person,
                role: Some(Role::Decider),
            } => {
                self.need_team(team)?;
                if self.deciders.contains_key(&(team.clone(), person.clone())) {
                    Ok(Changed)
                } else {
                    Ok(Unchanged)
                }
            }
            OrgRecord::RoleRevoked { role: Some(_), .. } => Err(OrgRefusal::RoleScope),
            OrgRecord::RoleRevoked {
                team: None, person, ..
            } => {
                if !self.is_org_admin(person) {
                    Ok(Unchanged)
                } else if self.org_admins.len() == 1 {
                    Err(OrgRefusal::LastOrgAdmin)
                } else {
                    Ok(Changed)
                }
            }
            OrgRecord::RoleRevoked {
                team: Some(team),
                person,
                ..
            } => {
                self.need_team(team)?;
                match self.member(team, person) {
                    None => Ok(Unchanged),
                    Some(m)
                        if m.role == Role::Admin
                            && m.repos.is_empty()
                            && self.admins_in(team) == 1 =>
                    {
                        Err(OrgRefusal::LastAdmin)
                    }
                    Some(_) => Ok(Changed),
                }
            }
            OrgRecord::AgentAdded {
                team,
                agent,
                token_sha256,
            } => {
                self.need_team(team)?;
                if let Some(existing) = self.agent(team, agent) {
                    return if existing.token == *token_sha256 && !existing.revoked {
                        Ok(Unchanged)
                    } else {
                        Err(OrgRefusal::NameTaken)
                    };
                }
                if self.token_in_use(token_sha256) {
                    return Err(OrgRefusal::TokenInUse);
                }
                let live = self
                    .agents
                    .iter()
                    .filter(|((t, _), a)| t == team && !a.revoked)
                    .count();
                if live >= MAX_AGENTS_PER_TEAM {
                    return Err(OrgRefusal::TooMany);
                }
                Ok(Changed)
            }
            OrgRecord::AgentRevoked { team, agent } => {
                self.need_team(team)?;
                match self.agent(team, agent) {
                    None => Err(OrgRefusal::UnknownAgent),
                    Some(a) => Ok(if a.revoked { Unchanged } else { Changed }),
                }
            }
            OrgRecord::SourceAdded { team, source } => {
                self.need_team(team)?;
                if !label_ok(source) {
                    return Err(OrgRefusal::BadLabel);
                }
                match self.source_owner(source) {
                    None => Ok(Changed),
                    Some(owner) if owner == team => Ok(Unchanged),
                    Some(_) => Err(OrgRefusal::SourceOwned),
                }
            }
            OrgRecord::IngestAdded {
                team,
                name,
                token_sha256,
            } => {
                self.need_team(team)?;
                if let Some(existing) = self.ingest.get(&(team.clone(), name.clone())) {
                    return if existing == token_sha256 {
                        Ok(Unchanged)
                    } else {
                        Err(OrgRefusal::NameTaken)
                    };
                }
                if self.token_in_use(token_sha256) {
                    return Err(OrgRefusal::TokenInUse);
                }
                if self.ingest.keys().filter(|(t, _)| t == team).count() >= MAX_INGEST_PER_TEAM {
                    return Err(OrgRefusal::TooMany);
                }
                Ok(Changed)
            }
            OrgRecord::GrantAdded {
                team,
                from_team,
                agents,
                repos,
                max_pending,
            } => {
                self.need_team(team)?;
                self.need_team(from_team)?;
                if team == from_team {
                    return Err(OrgRefusal::OwnGrant);
                }
                if agents.len() > MAX_GRANT_AGENTS || repos.len() > MAX_ROLE_REPOS {
                    return Err(OrgRefusal::TooMany);
                }
                if !self.owns_all(team, repos) {
                    return Err(OrgRefusal::UnknownSource);
                }
                let grant = Grant {
                    team: team.clone(),
                    from_team: from_team.clone(),
                    agents: agents.clone(),
                    repos: repos.clone(),
                    max_pending: *max_pending,
                };
                if self.grants.contains(&grant) {
                    return Ok(Unchanged);
                }
                if self.grants.iter().filter(|g| g.team == *team).count() >= MAX_GRANTS_PER_TEAM {
                    return Err(OrgRefusal::TooMany);
                }
                Ok(Changed)
            }
        }
    }

    /// Takes a record into the tables if the check accepts it.
    pub fn apply(&mut self, logged: &OrgLogged) -> Result<Applied, OrgRefusal> {
        let applied = self.check(logged)?;
        if applied == Applied::Unchanged {
            return Ok(applied);
        }
        let by = logged.by.clone();
        match &logged.record {
            OrgRecord::TeamCreated {
                team,
                display_name,
                adopted,
            } => {
                self.teams.insert(
                    team.clone(),
                    Team {
                        display_name: display_name.clone(),
                        adopted: *adopted,
                        created_ms: logged.at_ms,
                    },
                );
            }
            OrgRecord::PersonAdded {
                person,
                token_sha256,
                subject,
            } => {
                self.people.insert(
                    person.clone(),
                    Person {
                        token: token_sha256.clone(),
                        subject: subject.clone(),
                    },
                );
            }
            OrgRecord::RoleGranted {
                team: None, person, ..
            } => {
                self.org_admins.insert(person.clone());
            }
            OrgRecord::RoleGranted {
                team: Some(team),
                person,
                role: Role::Decider,
                repos,
            } => {
                self.deciders.insert(
                    (team.clone(), person.clone()),
                    DeciderGrant {
                        repos: repos.clone(),
                        granted_by: by,
                    },
                );
            }
            OrgRecord::RoleGranted {
                team: Some(team),
                person,
                role,
                repos,
            } => {
                self.members.insert(
                    (team.clone(), person.clone()),
                    Member {
                        role: *role,
                        repos: repos.clone(),
                        granted_by: by,
                    },
                );
            }
            OrgRecord::RoleRevoked {
                team: None, person, ..
            } => {
                self.org_admins.remove(person);
            }
            OrgRecord::RoleRevoked {
                team: Some(team),
                person,
                role: Some(_),
            } => {
                self.deciders.remove(&(team.clone(), person.clone()));
            }
            OrgRecord::RoleRevoked {
                team: Some(team),
                person,
                role: None,
            } => {
                // Leaving the team ends every grant held in it.
                let key = (team.clone(), person.clone());
                self.members.remove(&key);
                self.deciders.remove(&key);
            }
            OrgRecord::AgentAdded {
                team,
                agent,
                token_sha256,
            } => {
                self.agents.insert(
                    (team.clone(), agent.clone()),
                    Agent {
                        token: token_sha256.clone(),
                        added_by: by,
                        revoked: false,
                    },
                );
            }
            OrgRecord::AgentRevoked { team, agent } => {
                if let Some(a) = self.agents.get_mut(&(team.clone(), agent.clone())) {
                    a.revoked = true;
                }
            }
            OrgRecord::SourceAdded { team, source } => {
                self.sources.insert(source.clone(), team.clone());
                self.removed.remove(source);
            }
            OrgRecord::IngestAdded {
                team,
                name,
                token_sha256,
            } => {
                self.ingest
                    .insert((team.clone(), name.clone()), token_sha256.clone());
            }
            OrgRecord::GrantAdded {
                team,
                from_team,
                agents,
                repos,
                max_pending,
            } => self.grants.push(Grant {
                team: team.clone(),
                from_team: from_team.clone(),
                agents: agents.clone(),
                repos: repos.clone(),
                max_pending: *max_pending,
            }),
            OrgRecord::FormatRaised { to } => self.format = *to,
            OrgRecord::ConnectionSet {
                team,
                name,
                vendor,
                group,
                pool,
                sources,
                secret,
                app,
            } => {
                let key = (team.clone(), name.clone());
                let next = self.next_connection(&key, vendor, group, pool, sources, secret, app);
                self.connections.insert(key, next);
            }
            OrgRecord::IngestKeyAdded {
                team,
                group,
                key,
                public,
            } => {
                self.keys
                    .entry((team.clone(), group.clone()))
                    .or_default()
                    .insert(key.clone(), public.clone());
            }
            OrgRecord::IngestKeyRetired { team, group, key } => {
                let at = (team.clone(), group.clone());
                if let Some(k) = self.keys.get_mut(&at) {
                    k.remove(key);
                    if k.is_empty() {
                        self.keys.remove(&at);
                    }
                }
            }
            OrgRecord::SourcesConnected {
                team,
                connection,
                sources,
            } => {
                let key = (team.clone(), connection.clone());
                for cs in sources {
                    if self.connected.contains_key(&cs.source) {
                        continue;
                    }
                    self.sources.insert(cs.source.clone(), team.clone());
                    self.removed.remove(&cs.source);
                    self.connected.insert(
                        cs.source.clone(),
                        ConnectedSource {
                            team: team.clone(),
                            connection: connection.clone(),
                            level: cs.level,
                            rules: cs.choice(),
                            paused: true,
                            changed_ms: logged.at_ms,
                        },
                    );
                    if let Some(c) = self.connections.get_mut(&key)
                        && !c.sources.contains(&cs.source)
                    {
                        c.sources.push(cs.source.clone());
                    }
                }
            }
            OrgRecord::RulesTemplateSet { team, name, rules } => {
                self.templates
                    .insert((team.clone(), name.clone()), rules.clone());
            }
            OrgRecord::RulesSet {
                source,
                template,
                overrides,
                rules,
                ..
            } => {
                if let Some(cs) = self.connected.get_mut(source.as_str()) {
                    cs.rules = SourceRules {
                        template: template.clone(),
                        overrides: overrides.clone(),
                        rules: rules.clone(),
                    };
                    cs.changed_ms = logged.at_ms;
                }
            }
            OrgRecord::SourcePaused { sources, .. } | OrgRecord::SourceResumed { sources, .. } => {
                let pause = matches!(logged.record, OrgRecord::SourcePaused { .. });
                for s in sources {
                    if let Some(cs) = self.connected.get_mut(s.as_str())
                        && cs.paused != pause
                    {
                        cs.paused = pause;
                        cs.changed_ms = logged.at_ms;
                    }
                }
            }
            OrgRecord::SourceRemoved { team, sources } => {
                for s in sources {
                    if self.sources.get(s.as_str()) != Some(team) {
                        continue;
                    }
                    self.sources.remove(s.as_str());
                    self.connected.remove(s.as_str());
                    self.removed.insert(s.clone(), team.clone());
                    for ((t, _), c) in &mut self.connections {
                        if t == team {
                            c.sources.retain(|x| x != s);
                        }
                    }
                }
            }
            OrgRecord::ConnectionRotated {
                team,
                name,
                version,
            } => {
                if let Some(c) = self.connections.get_mut(&(team.clone(), name.clone())) {
                    c.secret_version = *version;
                }
            }
            OrgRecord::ConnectionRemoved { team, name } => {
                self.connections.remove(&(team.clone(), name.clone()));
            }
            OrgRecord::BudgetSet {
                pool,
                per_hour,
                kept_back,
                wake_cap,
            } => {
                self.budgets.insert(
                    pool.clone(),
                    Budget {
                        per_hour: *per_hour,
                        kept_back: *kept_back,
                        wake_cap: *wake_cap,
                    },
                );
            }
        }
        Ok(applied)
    }
}

impl OrgState {
    /// The connection a `connection_set` leaves. The secret version starts
    /// at 1 and moves on when the reference changes, as a rotation does.
    #[allow(clippy::too_many_arguments)]
    fn next_connection(
        &self,
        key: &(TeamName, Key),
        vendor: &str,
        group: &Key,
        pool: &Key,
        sources: &[String],
        secret: &Option<String>,
        app: &Option<ConnectionApp>,
    ) -> Connection {
        let old = self.connections.get(key);
        let secret_version = match old {
            Some(c) if c.secret == *secret => c.secret_version,
            Some(c) if secret.is_some() => c.secret_version + 1,
            None if secret.is_some() => 1,
            _ => 0,
        };
        Connection {
            vendor: vendor.to_owned(),
            group: group.clone(),
            pool: pool.clone(),
            sources: sources.to_vec(),
            secret: secret.clone(),
            secret_version,
            app: app.clone(),
        }
    }
}

/// `none`, `file:<name>` naming a plain file in the worker's secrets folder,
/// or `sealed:<name>` with the connection's own name, so one connection
/// cannot point its workers at another's pasted secret.
fn secret_ok(s: &str, connection: &Key) -> bool {
    s == "none"
        || s.strip_prefix("file:").is_some_and(is_valid_key)
        || s.strip_prefix("sealed:") == Some(connection.as_str())
}

/// The record's size as the log stores it.
fn record_bytes(record: &OrgRecord) -> usize {
    serde_json::to_vec(record).map_or(usize::MAX, |v| v.len())
}

/// A source, display name or subject: 1 to [`MAX_LABEL_BYTES`] bytes, no control characters.
fn label_ok(s: &str) -> bool {
    (1..=MAX_LABEL_BYTES).contains(&s.len()) && !s.chars().any(char::is_control)
}
