//! What the files say should be, beside what is (#770): an element that is
//! `planned` or `retiring`, a planned `uses`, and `rules` that forbid one part
//! from using another. [`Architecture::violations`] holds links against the
//! rules; `arch check` fails on a declared `uses` that breaks one.

use serde::{Deserialize, Serialize};
use yaml_rust2::Yaml;

use super::{Architecture, Kind};

/// The most rules all the files may hold together.
pub const MAX_RULES: usize = 200;
/// The most patterns on one side of a rule.
pub const MAX_RULE_PATTERNS: usize = 20;
/// The longest pattern, in bytes.
pub const MAX_PATTERN_BYTES: usize = 200;
/// The longest `about` on a rule, in bytes.
pub const MAX_RULE_ABOUT: usize = 500;

/// Where an element stands against the target.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ElementState {
    /// Meant to exist and not built yet: nothing on disk is checked for it.
    Planned,
    /// On its way out: every check still holds, and nothing new should use it.
    Retiring,
}

impl ElementState {
    pub fn from_key(s: &str) -> Option<Self> {
        match s {
            "planned" => Some(Self::Planned),
            "retiring" => Some(Self::Retiring),
            _ => None,
        }
    }

    /// The kinds that take a `state`: the levels people decide at.
    pub fn allowed_on(kind: Kind) -> bool {
        matches!(
            kind,
            Kind::Container | Kind::Component | Kind::Module | Kind::Interface
        )
    }
}

/// One part that must never use another: every element `deny` matches, and
/// everything inside it, uses nothing `uses` matches or anything inside it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rule {
    pub deny: Vec<String>,
    pub uses: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub about: Option<String>,
    /// The file under `architecture/` that holds it.
    #[serde(default)]
    pub file: String,
}

/// A link that breaks a rule.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Violation {
    pub from: String,
    pub to: String,
    /// The index of the rule in [`Architecture::rules`].
    pub rule: usize,
}

/// Whether `pattern` matches the full id `id`: segments split at `/`, `*`
/// within one segment, and a `**` segment for any number of segments.
pub fn pattern_matches(pattern: &str, id: &str) -> bool {
    !id.is_empty() && crate::work_fold::glob_matches(pattern, id)
}

/// Whether `pattern` matches `id` or an element `id` sits inside.
pub fn applies(pattern: &str, id: &str) -> bool {
    let mut at = id;
    loop {
        if pattern_matches(pattern, at) {
            return true;
        }
        match at.rsplit_once('/') {
            Some((up, _)) => at = up,
            None => return false,
        }
    }
}

/// Why a pattern cannot be used, or None.
pub(super) fn pattern_problem(p: &str) -> Option<String> {
    if p.is_empty() {
        return Some("has an empty pattern".into());
    }
    if p.len() > MAX_PATTERN_BYTES {
        return Some(format!("has a pattern over {MAX_PATTERN_BYTES} bytes"));
    }
    let ok = p.split('/').all(|seg| {
        !seg.is_empty()
            && seg != "."
            && seg != ".."
            && seg
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '*' | '?'))
    });
    (!ok).then(|| format!("has pattern `{p}`; use ids, `*` and `**` between `/`"))
}

/// A rule's side as written: one pattern or a list of them.
pub(super) fn patterns(y: &Yaml) -> Option<Vec<String>> {
    match y {
        Yaml::String(s) => Some(vec![s.trim().to_owned()]),
        Yaml::Array(a) => a
            .iter()
            .map(|p| p.as_str().map(|s| s.trim().to_owned()))
            .collect(),
        _ => None,
    }
}

impl Architecture {
    /// The rules each of `links` breaks, as `(from, to)` full ids. A link
    /// inside the part a rule denies, to a part it names, breaks it however
    /// deep its ends sit.
    pub fn violations<'a>(
        &self,
        links: impl IntoIterator<Item = (&'a str, &'a str)>,
    ) -> Vec<Violation> {
        let mut out = Vec::new();
        for (from, to) in links {
            for (i, r) in self.rules.iter().enumerate() {
                let denied = r.deny.iter().any(|p| applies(p, from));
                // A part using what sits inside it is not a dependency on another part.
                if denied && r.uses.iter().any(|p| applies(p, to)) && !super::under(to, from) {
                    out.push(Violation {
                        from: from.to_owned(),
                        to: to.to_owned(),
                        rule: i,
                    });
                }
            }
        }
        out.sort();
        out.dedup();
        out
    }

    /// The rules the `uses` in the files break, planned ones included.
    pub fn declared_violations(&self) -> Vec<Violation> {
        self.violations(
            self.relations
                .iter()
                .map(|r| (r.from.as_str(), r.to.as_str())),
        )
    }

    /// A rule's text for a person: "core/** must not use tracker/**, ingest/**".
    pub fn rule_text(&self, i: usize) -> String {
        let Some(r) = self.rules.get(i) else {
            return String::new();
        };
        format!("{} must not use {}", r.deny.join(", "), r.uses.join(", "))
    }
}

#[cfg(test)]
mod tests;
