//! Who may call the tracker. Felix has no way to ask which principal a token
//! belongs to, so the tracker reads a token map from a file. Each agent's token
//! maps to its name, and the name is what goes on its records.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use kbl_core::names::{AgentName, Key};
use kbl_core::org::TokenHash;
use kbl_core::work::Target;
use serde::Deserialize;

/// A JSON object read as pairs, so a token listed twice is seen instead of overwritten.
struct Pairs<T>(Vec<(String, T)>);

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Pairs<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct V<T>(std::marker::PhantomData<T>);
        impl<'de, T: Deserialize<'de>> serde::de::Visitor<'de> for V<T> {
            type Value = Pairs<T>;
            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("an object")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut m: A,
            ) -> Result<Pairs<T>, A::Error> {
                let mut pairs = Vec::new();
                while let Some(pair) = m.next_entry()? {
                    pairs.push(pair);
                }
                Ok(Pairs(pairs))
            }
        }
        d.deserialize_map(V(std::marker::PhantomData))
    }
}

/// The sources an ingest worker can be tied to.
const KNOWN_SOURCES: [&str; 4] = ["github", "jira", "ado", "gitlab"];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    /// Token to agent name.
    #[serde(default = "Pairs::empty")]
    agents: Pairs<AgentName>,
    /// Token to a person's key. A person may append the records a person may write.
    #[serde(default = "Pairs::empty")]
    people: Pairs<Key>,
    /// Token to an ingest worker's key. It may append the upstream sync records and keep its cursor.
    #[serde(default = "Pairs::empty")]
    ingest: Pairs<Key>,
    /// Ingest worker key to the one source it works for, such as `github`,
    /// `jira`, `ado` or `gitlab`. A listed worker acts only on that source's roots, besides the
    /// pull request state the `github` worker records on any root. A worker
    /// not listed is not tied to a source.
    #[serde(default)]
    ingest_sources: BTreeMap<String, String>,
    /// Agent name to the `source:owner/repo` targets it may reach outside its own tree.
    #[serde(default)]
    grants: BTreeMap<String, Vec<String>>,
    /// Person key to the email, or emails, sign-in matches them by
    /// (docs/design/sign-in.md).
    #[serde(default)]
    emails: BTreeMap<String, Emails>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Emails {
    One(String),
    Many(Vec<String>),
}

/// Agent name to the targets (a source and a repo in it) it may file
/// prerequisites in and link to, beyond the target of the tree it is working in.
pub(crate) type Grants = BTreeMap<String, Vec<Target>>;

impl<T> Pairs<T> {
    fn empty() -> Self {
        Pairs(Vec::new())
    }
}

#[derive(Clone)]
pub(crate) enum Caller {
    Agent(AgentName),
    Person(Key),
    Ingest(Worker),
}

impl Worker {
    /// Whether the worker may read and save the state kept for `source`: an
    /// adapter's name, or a `vendor:repo` source id of it.
    pub(crate) fn may_keep(&self, source: &str) -> bool {
        let vendor = source.split_once(':').map_or(source, |(v, _)| v);
        self.source.as_deref().is_none_or(|own| own == vendor)
    }
}

/// An ingest worker, and the source it is tied to if the token file ties it.
#[derive(Clone)]
pub(crate) struct Worker {
    pub(crate) key: Key,
    pub(crate) source: Option<String>,
    /// Minted for one team and on `org.events`, so it reaches only the
    /// sources that team owns. The token file's workers are not.
    pub(crate) team_bound: bool,
}

#[derive(Clone, Default)]
pub(crate) struct Tokens {
    agents: Vec<(String, AgentName)>,
    people: Vec<(String, Key)>,
    ingest: Vec<(String, Worker)>,
    grants: Grants,
    /// Lowercased email to person.
    emails: Vec<(String, Key)>,
}

impl Tokens {
    /// Reads the token file. It holds credentials, so it must be readable by its
    /// owner only.
    pub(crate) fn load(path: &Path) -> Result<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(path)
                .with_context(|| format!("read the token file {}", path.display()))?
                .permissions()
                .mode()
                & 0o777;
            anyhow::ensure!(
                mode == 0o600 || mode == 0o400,
                "the token file {} has mode {mode:o}; set it to 600 or 400",
                path.display()
            );
        }
        let text = std::fs::read_to_string(path)
            .with_context(|| format!("read the token file {}", path.display()))?;
        Self::parse(&text).with_context(|| format!("parse the token file {}", path.display()))
    }

    pub(crate) fn parse(text: &str) -> Result<Self> {
        let file: File = serde_json::from_str(text)?;
        let mut seen = std::collections::HashSet::new();
        let all = file
            .agents
            .0
            .iter()
            .map(|(t, _)| t)
            .chain(file.people.0.iter().map(|(t, _)| t))
            .chain(file.ingest.0.iter().map(|(t, _)| t));
        for token in all {
            anyhow::ensure!(!token.is_empty(), "a token is empty");
            anyhow::ensure!(
                seen.insert(token.as_str()),
                "a token is listed more than once, or as both an agent and a person"
            );
        }
        let mut grants = Grants::new();
        for (agent, entries) in file.grants {
            anyhow::ensure!(
                file.agents.0.iter().any(|(_, a)| a.as_str() == agent),
                "grants name {agent:?}, which is not an agent"
            );
            let mut targets = Vec::new();
            for e in &entries {
                targets.push(grant_target(e).with_context(|| {
                    format!(
                        "the grant {e:?} for {agent:?} is not source:owner/repo; a grant names its source, such as github:GetFelix/felix"
                    )
                })?);
            }
            grants.insert(agent, targets);
        }
        for (worker, source) in &file.ingest_sources {
            anyhow::ensure!(
                file.ingest.0.iter().any(|(_, w)| w.as_str() == worker),
                "ingest_sources names {worker:?}, which is not an ingest worker"
            );
            Key::new(source.as_str()).map_err(|_| {
                anyhow::anyhow!("the source {source:?} for {worker:?} is not a key")
            })?;
            anyhow::ensure!(
                KNOWN_SOURCES.contains(&source.as_str()),
                "the source {source:?} for {worker:?} is not one of {KNOWN_SOURCES:?}"
            );
        }
        // One untied worker would reach the other sources' roots and cursors.
        if !file.ingest_sources.is_empty() {
            for (_, worker) in &file.ingest.0 {
                anyhow::ensure!(
                    file.ingest_sources.contains_key(worker.as_str()),
                    "ingest_sources ties some workers, so {:?} must be tied too",
                    worker.as_str()
                );
            }
        }
        let mut emails: Vec<(String, Key)> = Vec::new();
        for (person, list) in file.emails {
            let key = file
                .people
                .0
                .iter()
                .map(|(_, p)| p)
                .find(|p| p.as_str() == person)
                .with_context(|| format!("emails names {person:?}, who is not a person"))?;
            let list = match list {
                Emails::One(e) => vec![e],
                Emails::Many(l) => l,
            };
            for email in list {
                let email = email.trim().to_ascii_lowercase();
                anyhow::ensure!(
                    email
                        .split_once('@')
                        .is_some_and(|(l, d)| !l.is_empty() && !d.is_empty()),
                    "the email {email:?} for {person:?} is not an email"
                );
                anyhow::ensure!(
                    emails.iter().all(|(e, _)| *e != email),
                    "the email {email:?} is listed for more than one person"
                );
                emails.push((email, key.clone()));
            }
        }
        let ingest = file
            .ingest
            .0
            .into_iter()
            .map(|(token, key)| {
                let source = file.ingest_sources.get(key.as_str()).cloned();
                let worker = Worker {
                    key,
                    source,
                    team_bound: false,
                };
                (token, worker)
            })
            .collect();
        Ok(Self {
            agents: file.agents.0,
            people: file.people.0,
            ingest,
            grants,
            emails,
        })
    }

    /// Every token with who it names.
    pub(crate) fn entries(&self) -> impl Iterator<Item = (&str, Caller)> {
        let agents = self
            .agents
            .iter()
            .map(|(t, a)| (t.as_str(), Caller::Agent(a.clone())));
        let people = self
            .people
            .iter()
            .map(|(t, p)| (t.as_str(), Caller::Person(p.clone())));
        let ingest = self
            .ingest
            .iter()
            .map(|(t, w)| (t.as_str(), Caller::Ingest(w.clone())));
        agents.chain(people).chain(ingest)
    }

    /// The people only: what every team other than the token file's own
    /// knows of the file, since its people are org admins.
    pub(crate) fn people_only(&self) -> Tokens {
        Tokens {
            people: self.people.clone(),
            emails: self.emails.clone(),
            ..Tokens::default()
        }
    }

    pub(crate) fn agent_names(&self) -> Vec<AgentName> {
        self.agents.iter().map(|(_, a)| a.clone()).collect()
    }

    pub(crate) fn has_ingest(&self, worker: &str) -> bool {
        self.ingest.iter().any(|(_, w)| w.key.as_str() == worker)
    }

    pub(crate) fn has_person(&self, person: &Key) -> bool {
        self.people.iter().any(|(_, p)| p == person)
    }

    /// The person the token file gives `email` to, ignoring case.
    pub(crate) fn person_by_email(&self, email: &str) -> Option<Key> {
        let email = email.to_ascii_lowercase();
        self.emails
            .iter()
            .find(|(e, _)| *e == email)
            .map(|(_, p)| p.clone())
    }

    pub(crate) fn has_agent(&self, name: &str) -> bool {
        self.agents.iter().any(|(_, a)| a.as_str() == name)
    }

    /// The hash of the token the file gives the agent `name`.
    pub(crate) fn agent_token(&self, name: &str) -> Option<TokenHash> {
        self.agents
            .iter()
            .find(|(_, a)| a.as_str() == name)
            .map(|(t, _)| TokenHash::of(t))
    }

    pub(crate) fn grants(&self) -> Grants {
        self.grants.clone()
    }

    /// Looks the token up without stopping at the first match or at the first
    /// differing byte, so response time does not tell how much of a token is right.
    pub(crate) fn who(&self, token: &str) -> Option<Caller> {
        let mut found = None;
        for (t, agent) in &self.agents {
            if same(t, token) {
                found = Some(Caller::Agent(agent.clone()));
            }
        }
        for (t, person) in &self.people {
            if same(t, token) {
                found = Some(Caller::Person(person.clone()));
            }
        }
        for (t, worker) in &self.ingest {
            if same(t, token) {
                found = Some(Caller::Ingest(worker.clone()));
            }
        }
        found
    }
}

/// Equal in time that depends on the lengths only.
fn same(a: &str, b: &str) -> bool {
    let (a, b) = (a.as_bytes(), b.as_bytes());
    let mut diff = a.len() ^ b.len();
    for i in 0..a.len().max(b.len()) {
        diff |= usize::from(a.get(i).copied().unwrap_or(0) ^ b.get(i).copied().unwrap_or(0));
    }
    diff == 0
}

/// Reads a grant entry. The source is part of it, so a grant for a GitHub repo
/// does not also reach a repo of the same name in another source.
fn grant_target(entry: &str) -> Option<Target> {
    let (source, repo) = entry.split_once(':')?;
    let named = |s: &str| !s.is_empty() && !s.contains(|c: char| c.is_whitespace() || c == ':');
    let (owner, name) = repo.split_once('/')?;
    (named(source) && named(owner) && named(name) && !name.contains('/')).then(|| Target {
        source: source.to_owned(),
        repo: repo.to_owned(),
    })
}

#[cfg(test)]
mod tests;
