//! What `org.events` holds: which teams exist, who is in them, and the hash of
//! every token. See [Teams in design.md](../../docs/design.md#teams).
//!
//! Like `work.events`, the log is the record and a fold ([`crate::org_fold`])
//! turns it into tables. The tracker is its only writer. No token is ever on
//! it, only [`TokenHash`], the SHA-256 of a 32-byte random token.

use std::fmt;

use serde::{Deserialize, Deserializer, Serialize};
use sha2::{Digest, Sha256};

use crate::codec::{Codec, DecodeError};
use crate::names::{InvalidName, Key, is_valid_key};

/// The stream every change to the org goes on.
pub const ORG_EVENTS: &str = "org.events";

/// The namespace that holds [`ORG_EVENTS`]. No team may take this name.
pub const ORG_NAMESPACE: &str = "kbl";

/// The cache that holds the org writer's lease.
pub const ORG_TRACKER_CACHE: &str = "org.tracker";

/// The format of every record before one is added that an older fold would
/// read differently. A record in this format is written without `v`.
pub const ORG_FORMAT_V1: u32 = 1;

/// Adds `format_raised`, `connection_set` and `budget_set`.
pub const ORG_FORMAT_V2: u32 = 2;

/// Adds the sources a team connects and their rules: `sources_connected`,
/// `rules_template_set`, `rules_set`, `source_paused`, `source_resumed`,
/// `source_removed`, `connection_rotated`, `connection_removed`, and a secret
/// reference on `connection_set`.
pub const ORG_FORMAT_V3: u32 = 3;

/// Adds the `decider` grant: `role_granted` with role `decider`, and
/// `role_revoked` with a `role`.
pub const ORG_FORMAT_V4: u32 = 4;

/// Adds worker keys (`ingest_key_added`, `ingest_key_retired`), a `sealed:`
/// secret reference and a GitHub App on `connection_set`.
pub const ORG_FORMAT_V5: u32 = 5;

/// The highest format this build reads and writes.
pub const ORG_FORMAT: u32 = ORG_FORMAT_V5;

/// Most active worker keys one group may have: every sealed secret of the
/// group is sealed to all of them.
pub const MAX_KEYS_PER_GROUP: usize = crate::sealed::MAX_RECIPIENTS;

/// Bounds one `connection_set`, so no single record makes the org fold slow.
pub const MAX_CONNECTION_SOURCES: usize = 1000;

pub const MAX_CONNECTIONS_PER_TEAM: usize = 64;

/// Most live agents one team may have. Revoking one frees a place, but its
/// name stays taken, so a name in the audit trail names one agent.
pub const MAX_AGENTS_PER_TEAM: usize = 256;

/// Most ingest tokens one team may have.
pub const MAX_INGEST_PER_TEAM: usize = 32;

/// Most grants one receiving team may hold.
pub const MAX_GRANTS_PER_TEAM: usize = 256;

/// Longest source, repo or display name, in bytes.
pub const MAX_LABEL_BYTES: usize = 256;

/// Most repos one member's role, or one grant, may list.
pub const MAX_ROLE_REPOS: usize = 64;

/// Most agents one grant may list.
pub const MAX_GRANT_AGENTS: usize = 64;

/// Most sources one `sources_connected`, `source_paused`, `source_resumed`
/// or `source_removed` may list. More take more records.
pub const MAX_SOURCES_PER_RECORD: usize = 100;

/// Most bytes one `rules_set` or `rules_template_set` may take, so no record
/// makes the fold slow.
pub const MAX_RULES_RECORD_BYTES: usize = 64 * 1024;

/// Most bytes one `sources_connected` may take.
pub const MAX_CONNECT_RECORD_BYTES: usize = 256 * 1024;

/// Most rule templates one team may keep.
pub const MAX_TEMPLATES_PER_TEAM: usize = 256;

/// What a connected source's credential was shown to be allowed: `read`
/// only, or `write` back as well. A rule that writes back needs `write`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    #[default]
    Read,
    Write,
}

/// One source in a `sources_connected`: its id, its level, and its rules as
/// a `rules_set` would give them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ConnectedSource {
    pub source: String,
    #[serde(default)]
    pub level: Access,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Key>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub overrides: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<serde_json::Value>,
}

impl ConnectedSource {
    pub fn choice(&self) -> SourceRules {
        SourceRules {
            template: self.template.clone(),
            overrides: self.overrides.clone(),
            rules: self.rules.clone(),
        }
    }
}

/// A source's rules: a template's, with `overrides` set on each of its
/// rules, or a whole list. Each rule is ingest's schema
/// ([`crate::intake::Rule`]); `repo` is the source's own and may be left out.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRules {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub template: Option<Key>,
    #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
    pub overrides: serde_json::Map<String, serde_json::Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rules: Vec<serde_json::Value>,
}

/// A team's name, which is also the name of its Felix namespace. It follows
/// the key rule and is not [`ORG_NAMESPACE`].
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct TeamName(String);

impl TeamName {
    pub fn new(s: impl Into<String>) -> Result<Self, InvalidName> {
        let s = s.into();
        if is_valid_key(&s) && s != ORG_NAMESPACE {
            Ok(Self(s))
        } else {
            Err(InvalidName(s))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for TeamName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::str::FromStr for TeamName {
    type Err = InvalidName;
    fn from_str(s: &str) -> Result<Self, InvalidName> {
        Self::new(s)
    }
}

impl<'de> Deserialize<'de> for TeamName {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::new(String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// The SHA-256 of a token, as 64 lowercase hex characters.
#[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
#[serde(transparent)]
pub struct TokenHash(String);

impl fmt::Debug for TokenHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "TokenHash({}..)", &self.0[..8])
    }
}

impl TokenHash {
    /// The hash of `token`.
    pub fn of(token: &str) -> Self {
        let digest = Sha256::digest(token.as_bytes());
        let mut hex = String::with_capacity(64);
        for b in digest {
            hex.push_str(&format!("{b:02x}"));
        }
        Self(hex)
    }

    /// Parses the hex form a record carries.
    pub fn parse(s: &str) -> Result<Self, InvalidTokenHash> {
        let ok = s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        if ok {
            Ok(Self(s.to_string()))
        } else {
            Err(InvalidTokenHash)
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Whether `token` hashes to this. The comparison does not stop at the
    /// first differing byte.
    pub fn matches(&self, token: &str) -> bool {
        Self::of(token).ct_eq(self)
    }

    /// Equality that takes the same time wherever the hashes differ.
    pub fn ct_eq(&self, other: &Self) -> bool {
        self.0
            .bytes()
            .zip(other.0.bytes())
            .fold(0u8, |acc, (a, b)| acc | (a ^ b))
            == 0
    }
}

/// A string that is not a token hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvalidTokenHash;

impl fmt::Display for InvalidTokenHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("a token hash is 64 lowercase hex characters")
    }
}

impl std::error::Error for InvalidTokenHash {}

impl<'de> Deserialize<'de> for TokenHash {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        Self::parse(&String::deserialize(d)?).map_err(serde::de::Error::custom)
    }
}

/// What a member may do in a team, lowest first. Each role adds to the one
/// before it. `OrgAdmin` is the one role outside any team.
///
/// `Decider` is not on the ladder: it is a second grant held beside a member's
/// role, so no member's role is ever `Decider`. It sorts first so a comparison
/// against a rung can never let it through.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Decider,
    Viewer,
    Reviewer,
    Triager,
    Admin,
    OrgAdmin,
}

/// What a record says happened. `kind` is the variant name in snake case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum OrgRecord {
    /// A team and its namespace. `adopted` marks the namespace a single-team
    /// instance already used, whose log was not touched.
    TeamCreated {
        team: TeamName,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        display_name: Option<String>,
        #[serde(default, skip_serializing_if = "is_false")]
        adopted: bool,
    },
    /// Someone who signs in. A person belongs to the org, not to a team.
    PersonAdded {
        person: Key,
        token_sha256: TokenHash,
        /// The OIDC subject the person signs in with, when they use the dashboard.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        subject: Option<String>,
    },
    /// A person's role in a team, or `org_admin` with no team. A later one for
    /// the same person and team replaces the earlier. `repos` narrows the role
    /// to some of the team's sources; empty is all of them.
    RoleGranted {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        team: Option<TeamName>,
        person: Key,
        role: Role,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        repos: Vec<String>,
    },
    /// A person leaves a team, or loses `org_admin`. With `role: decider` only
    /// the decider grant ends and the member stays.
    RoleRevoked {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        team: Option<TeamName>,
        person: Key,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        role: Option<Role>,
    },
    /// An agent and its token, bound to one team.
    AgentAdded {
        team: TeamName,
        agent: Key,
        token_sha256: TokenHash,
    },
    /// The agent's token stops working and its name is never reused.
    AgentRevoked { team: TeamName, agent: Key },
    /// An upstream repo or project a team owns, such as `github:GetFelix/felix`.
    SourceAdded { team: TeamName, source: String },
    /// An ingest token bound to one team.
    IngestAdded {
        team: TeamName,
        name: Key,
        token_sha256: TokenHash,
    },
    /// Lets `from_team`'s agents file prerequisites into `team`'s Triage.
    GrantAdded {
        team: TeamName,
        from_team: TeamName,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        agents: Vec<Key>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        repos: Vec<String>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        max_pending: Option<u32>,
    },
    /// Raises the org log's format. Stamped with the format it raises to, so
    /// a reader that cannot read what follows stops at the raise itself.
    FormatRaised { to: u32 },
    /// The credential ingest uses for one upstream account, the worker group
    /// that serves it, the budget pool it spends from, and which of the
    /// team's sources it serves. Replaces the team's connection of that name.
    ConnectionSet {
        team: TeamName,
        name: Key,
        vendor: String,
        group: Key,
        pool: Key,
        sources: Vec<String>,
        /// Where the worker finds the credential: `none`, or `file:<name>`,
        /// a file in the worker's secrets folder that its `allowed_secrets`
        /// must list. Never the secret itself. Set, the record is format 3.
        /// `sealed:<name>`, the connection's own name, is a secret pasted in
        /// the dashboard and sealed to the group's worker keys (format 5).
        #[serde(default, skip_serializing_if = "Option::is_none")]
        secret: Option<String>,
        /// The GitHub App the workers act as. Its private key is the secret.
        /// Set, the record is format 5.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        app: Option<ConnectionApp>,
    },
    /// What a budget pool may spend an hour in the vendor's unit, the part of
    /// it kept back from polling, and the cap on wakes inside that part.
    BudgetSet {
        pool: Key,
        per_hour: u64,
        kept_back: u64,
        wake_cap: u64,
    },
    /// Sources a team connects through one of its connections, up to
    /// [`MAX_SOURCES_PER_RECORD`], each with its rules and level, in one
    /// record so a crash never leaves a source without its rules. Each
    /// starts paused. Takes the place of `source_added`, with the same
    /// one-team rule per source.
    SourcesConnected {
        team: TeamName,
        connection: Key,
        sources: Vec<ConnectedSource>,
    },
    /// A rule list a team's sources can name. Its rules have no `repo`: a
    /// template always means the source that names it.
    RulesTemplateSet {
        team: TeamName,
        name: Key,
        rules: Vec<serde_json::Value>,
    },
    /// A connected source's rules, replacing the last ones.
    RulesSet {
        team: TeamName,
        source: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        template: Option<Key>,
        #[serde(default, skip_serializing_if = "serde_json::Map::is_empty")]
        overrides: serde_json::Map<String, serde_json::Value>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        rules: Vec<serde_json::Value>,
    },
    /// Connected sources ingest stops reading until they are resumed.
    SourcePaused {
        team: TeamName,
        sources: Vec<String>,
    },
    SourceResumed {
        team: TeamName,
        sources: Vec<String>,
    },
    /// Sources the team gives up: ingest stops reading them, the tracker
    /// refuses ingest records for their roots, and another team may add them.
    SourceRemoved {
        team: TeamName,
        sources: Vec<String>,
    },
    /// The connection's secret has a new value, which workers read again.
    ConnectionRotated {
        team: TeamName,
        name: Key,
        version: u64,
    },
    /// The connection is gone. Refused while it serves a source.
    ConnectionRemoved { team: TeamName, name: Key },
    /// A worker's public key, registered by an org admin after comparing its
    /// fingerprint with the worker's own output. Secrets pasted for the
    /// group's connection are sealed to every active key of the group.
    IngestKeyAdded {
        team: TeamName,
        group: Key,
        /// The key's id, which the fold checks against `public`.
        key: Key,
        /// The X25519 public key in base64.
        public: String,
    },
    /// The key no longer receives new secrets. What was sealed to it before
    /// still opens with it, so a leaked key means rotating at the vendor.
    IngestKeyRetired {
        team: TeamName,
        group: Key,
        key: Key,
    },
}

/// The GitHub App a connection's workers act as, and which installation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConnectionApp {
    /// The App id (or client id) GitHub shows on the App's settings page.
    pub id: String,
    /// Exactly one of the two: the installation's id, or the organization
    /// or user it is installed on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub installation_org: Option<String>,
}

impl ConnectionApp {
    /// An id of 1 to 64 letters, digits, `-` and `.`, and exactly one
    /// installation, an organization being a plain name.
    pub fn is_valid(&self) -> bool {
        let id_ok = (1..=64).contains(&self.id.len())
            && self
                .id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.'));
        let org_ok = |o: &str| {
            (1..=64).contains(&o.len()) && o.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        };
        id_ok
            && match (&self.installation_id, &self.installation_org) {
                (Some(i), None) => *i > 0,
                (None, Some(o)) => org_ok(o),
                _ => false,
            }
    }
}

impl OrgRecord {
    /// The `kind` field this record is written with.
    pub fn kind(&self) -> &'static str {
        match self {
            OrgRecord::TeamCreated { .. } => "team_created",
            OrgRecord::PersonAdded { .. } => "person_added",
            OrgRecord::RoleGranted { .. } => "role_granted",
            OrgRecord::RoleRevoked { .. } => "role_revoked",
            OrgRecord::AgentAdded { .. } => "agent_added",
            OrgRecord::AgentRevoked { .. } => "agent_revoked",
            OrgRecord::SourceAdded { .. } => "source_added",
            OrgRecord::IngestAdded { .. } => "ingest_added",
            OrgRecord::GrantAdded { .. } => "grant_added",
            OrgRecord::FormatRaised { .. } => "format_raised",
            OrgRecord::ConnectionSet { .. } => "connection_set",
            OrgRecord::BudgetSet { .. } => "budget_set",
            OrgRecord::SourcesConnected { .. } => "sources_connected",
            OrgRecord::RulesTemplateSet { .. } => "rules_template_set",
            OrgRecord::RulesSet { .. } => "rules_set",
            OrgRecord::SourcePaused { .. } => "source_paused",
            OrgRecord::SourceResumed { .. } => "source_resumed",
            OrgRecord::SourceRemoved { .. } => "source_removed",
            OrgRecord::ConnectionRotated { .. } => "connection_rotated",
            OrgRecord::ConnectionRemoved { .. } => "connection_removed",
            OrgRecord::IngestKeyAdded { .. } => "ingest_key_added",
            OrgRecord::IngestKeyRetired { .. } => "ingest_key_retired",
        }
    }

    /// The lowest format whose readers fold this record as this build does.
    pub fn format(&self) -> u32 {
        // No wildcard: a new kind does not compile until it names its format.
        match self {
            OrgRecord::RoleGranted {
                role: Role::Decider,
                ..
            }
            | OrgRecord::RoleRevoked { role: Some(_), .. } => ORG_FORMAT_V4,
            OrgRecord::TeamCreated { .. }
            | OrgRecord::PersonAdded { .. }
            | OrgRecord::RoleGranted { .. }
            | OrgRecord::RoleRevoked { .. }
            | OrgRecord::AgentAdded { .. }
            | OrgRecord::AgentRevoked { .. }
            | OrgRecord::SourceAdded { .. }
            | OrgRecord::IngestAdded { .. }
            | OrgRecord::GrantAdded { .. } => ORG_FORMAT_V1,
            OrgRecord::FormatRaised { to } => (*to).max(ORG_FORMAT_V2),
            OrgRecord::ConnectionSet { app: Some(_), .. } => ORG_FORMAT_V5,
            OrgRecord::ConnectionSet {
                secret: Some(s), ..
            } if s.starts_with("sealed:") => ORG_FORMAT_V5,
            OrgRecord::IngestKeyAdded { .. } | OrgRecord::IngestKeyRetired { .. } => ORG_FORMAT_V5,
            OrgRecord::ConnectionSet {
                secret: Some(_), ..
            } => ORG_FORMAT_V3,
            OrgRecord::ConnectionSet { secret: None, .. } | OrgRecord::BudgetSet { .. } => {
                ORG_FORMAT_V2
            }
            OrgRecord::SourcesConnected { .. }
            | OrgRecord::RulesTemplateSet { .. }
            | OrgRecord::RulesSet { .. }
            | OrgRecord::SourcePaused { .. }
            | OrgRecord::SourceResumed { .. }
            | OrgRecord::SourceRemoved { .. }
            | OrgRecord::ConnectionRotated { .. }
            | OrgRecord::ConnectionRemoved { .. } => ORG_FORMAT_V3,
        }
    }
}

/// A record as it sits on `org.events`: its format, when, and who asked for it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrgLogged {
    /// Left out at [`ORG_FORMAT_V1`]. Decoding fails above [`ORG_FORMAT`]: use
    /// [`read`] to tell that from a malformed record.
    #[serde(
        default = "format_v1",
        skip_serializing_if = "is_format_v1",
        deserialize_with = "readable_format"
    )]
    pub v: u32,
    pub at_ms: u64,
    /// The person who asked, or the tracker's own name when it acted alone.
    /// The tracker sets it from the token, never from the payload.
    pub by: Key,
    #[serde(flatten)]
    pub record: OrgRecord,
}

impl OrgLogged {
    /// A record to append, stamped with the lowest format that reads it.
    pub fn new(at_ms: u64, by: Key, record: OrgRecord) -> Self {
        Self {
            v: record.format(),
            at_ms,
            by,
            record,
        }
    }
}

/// Why a payload on `org.events` was not read.
#[derive(Debug)]
pub enum OrgReadError {
    /// The record is of a format above [`ORG_FORMAT`]. The reader must stop:
    /// skipping it would fold a state its writer did not mean.
    Newer {
        v: u32,
    },
    Malformed(DecodeError),
}

impl fmt::Display for OrgReadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            OrgReadError::Newer { v } => write!(
                f,
                "the org record has format {v} and this build reads up to {ORG_FORMAT}: upgrade this reader"
            ),
            OrgReadError::Malformed(e) => e.fmt(f),
        }
    }
}

impl std::error::Error for OrgReadError {}

/// Decodes a payload of `org.events`, and says when it failed because the
/// record is newer than this build.
pub fn read(payload: &[u8]) -> Result<OrgLogged, OrgReadError> {
    #[derive(Deserialize)]
    struct Envelope {
        v: u64,
    }
    OrgLogged::decode(payload).map_err(|e| match serde_json::from_slice::<Envelope>(payload) {
        Ok(Envelope { v }) if v > u64::from(ORG_FORMAT) => OrgReadError::Newer {
            v: u32::try_from(v).unwrap_or(u32::MAX),
        },
        _ => OrgReadError::Malformed(e),
    })
}

fn format_v1() -> u32 {
    ORG_FORMAT_V1
}

fn is_format_v1(v: &u32) -> bool {
    *v == ORG_FORMAT_V1
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn readable_format<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    let v = u32::deserialize(d)?;
    if (ORG_FORMAT_V1..=ORG_FORMAT).contains(&v) {
        Ok(v)
    } else {
        Err(serde::de::Error::custom(format_args!(
            "org record format {v} is not one this build reads ({ORG_FORMAT_V1} to {ORG_FORMAT})"
        )))
    }
}
