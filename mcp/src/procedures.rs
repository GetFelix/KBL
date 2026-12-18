//! The work procedures (docs/design/kbl-builds-kbl.md, "Deliver skills at the
//! point of work"): `kbl-worker` and `kbl-escalate`, which every supervised
//! worker gets as the server's instructions, and one procedure per kind of work,
//! which the work client attaches to each claim of that kind, fresh or resumed.
//!
//! They ship in this binary. A directory can replace any of them by file name,
//! for a team that writes its own; a file there that cannot be read stops the
//! load, so a supervisor pauses its launches before a worker claims anything.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context as _, Result, bail};
use serde_json::{Value, json};

use kbl_core::work::procedure_revision;

/// Largest procedure file a directory may hold.
const MAX_TEXT: u64 = 64 * 1024;

/// The skills every supervised worker carries: (file, name).
const SKILLS: [(&str, &str, &str); 2] = [
    (
        "kbl-worker.md",
        "kbl-worker",
        include_str!("../procedures/kbl-worker.md"),
    ),
    (
        "kbl-escalate.md",
        "kbl-escalate",
        include_str!("../procedures/kbl-escalate.md"),
    ),
];

/// The procedure for each kind of work: (file, name, kinds, built-in text).
/// A pool takes only these kinds; work of any other kind has no procedure.
const BY_KIND: [(&str, &str, &[&str], &str); 15] = [
    (
        "triage.md",
        "kbl-triage",
        &["triage"],
        include_str!("../procedures/triage.md"),
    ),
    (
        "augment.md",
        "kbl-augment",
        &["augment"],
        include_str!("../procedures/augment.md"),
    ),
    (
        "fix.md",
        "kbl-fix",
        &["fix"],
        include_str!("../procedures/fix.md"),
    ),
    (
        "fix-check.md",
        "kbl-fix-check",
        &["fix_check", "update_branch"],
        include_str!("../procedures/fix-check.md"),
    ),
    (
        "review.md",
        "kbl-review",
        &["review"],
        include_str!("../procedures/review.md"),
    ),
    (
        "fix-main.md",
        "kbl-fix-main",
        &["fix_main"],
        include_str!("../procedures/fix-main.md"),
    ),
    (
        "spec-update.md",
        "kbl-spec-update",
        &["spec_update"],
        include_str!("../procedures/spec-update.md"),
    ),
    (
        "rework.md",
        "kbl-rework",
        &["rework"],
        include_str!("../procedures/rework.md"),
    ),
    (
        "analysis.md",
        "kbl-analysis",
        &["analysis"],
        include_str!("../procedures/analysis.md"),
    ),
    (
        "split.md",
        "kbl-split",
        &["split"],
        include_str!("../procedures/split.md"),
    ),
    (
        "question.md",
        "kbl-question",
        &["question"],
        include_str!("../procedures/question.md"),
    ),
    (
        "test.md",
        "kbl-test",
        &["test"],
        include_str!("../procedures/test.md"),
    ),
    (
        "resume.md",
        "kbl-resume",
        &["resume"],
        include_str!("../procedures/resume.md"),
    ),
    (
        "retro.md",
        "kbl-retro",
        &["retro"],
        include_str!("../procedures/retro.md"),
    ),
    (
        "architecture.md",
        "kbl-architecture",
        &["architecture"],
        include_str!("../procedures/architecture.md"),
    ),
];

/// The procedure for each review pass that has its own: (file, name, pass,
/// built-in text). A claim of a review whose `verify` is set takes `verify`.
/// It stays out of [`BY_KIND`]: a pool takes no `verify` kind, and a review
/// is claimed by tier.
const BY_PASS: [(&str, &str, &str, &str); 1] = [(
    "verify.md",
    "kbl-verify",
    "verify",
    include_str!("../procedures/verify.md"),
)];

/// One procedure: its name, the revision of its text, and the text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Procedure {
    pub(crate) name: &'static str,
    pub(crate) revision: String,
    pub(crate) text: String,
}

impl Procedure {
    fn new(name: &'static str, text: String) -> Self {
        Self {
            name,
            revision: procedure_revision(&text),
            text,
        }
    }

    /// As a claim reply carries it.
    pub(crate) fn json(&self) -> Value {
        json!({ "name": self.name, "revision": self.revision, "text": self.text })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Library {
    skills: Vec<Procedure>,
    by_kind: BTreeMap<&'static str, Procedure>,
    by_pass: BTreeMap<&'static str, Procedure>,
}

/// The kinds there is a procedure for.
pub(crate) fn kinds() -> Vec<&'static str> {
    BY_KIND
        .iter()
        .flat_map(|(_, _, k, _)| k.iter().copied())
        .collect()
}

impl Library {
    /// The procedures this binary ships.
    pub(crate) fn built_in() -> Self {
        Self::build(|_, text| Ok(text.to_owned())).expect("the built-in texts load")
    }

    /// The built-in procedures, each replaced by the file of the same name in
    /// `dir` when there is one. The directory must exist; a file in it that is
    /// not readable UTF-8 text of at most 64 KiB, or is empty, fails the load.
    pub(crate) fn load(dir: Option<&Path>) -> Result<Self> {
        let Some(dir) = dir else {
            return Ok(Self::built_in());
        };
        if !dir.is_dir() {
            bail!(
                "the procedures directory {} is not a directory",
                dir.display()
            );
        }
        Self::build(|file, text| {
            let path = dir.join(file);
            let meta = match std::fs::metadata(&path) {
                Ok(m) => m,
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(text.to_owned()),
                Err(e) => return Err(e).with_context(|| format!("read {}", path.display())),
            };
            if meta.len() > MAX_TEXT {
                bail!("{} is over {MAX_TEXT} bytes", path.display());
            }
            let own = std::fs::read_to_string(&path)
                .with_context(|| format!("read {} as UTF-8 text", path.display()))?;
            if own.trim().is_empty() {
                bail!("{} is empty", path.display());
            }
            Ok(own)
        })
    }

    fn build(read: impl Fn(&str, &str) -> Result<String>) -> Result<Self> {
        let skills = SKILLS
            .iter()
            .map(|(file, name, text)| Ok(Procedure::new(name, read(file, text)?)))
            .collect::<Result<_>>()?;
        let mut by_kind = BTreeMap::new();
        for (file, name, kinds, text) in BY_KIND {
            let p = Procedure::new(name, read(file, text)?);
            for k in kinds {
                by_kind.insert(*k, p.clone());
            }
        }
        let by_pass = BY_PASS
            .iter()
            .map(|(file, name, pass, text)| Ok((*pass, Procedure::new(name, read(file, text)?))))
            .collect::<Result<_>>()?;
        Ok(Self {
            skills,
            by_kind,
            by_pass,
        })
    }

    /// The procedure for a claim of `kind`, if there is one.
    pub(crate) fn for_kind(&self, kind: &str) -> Option<&Procedure> {
        self.by_kind.get(kind)
    }

    /// The procedure for a review of `pass`, if that pass has its own.
    pub(crate) fn for_pass(&self, pass: &str) -> Option<&Procedure> {
        self.by_pass.get(pass)
    }

    /// `kbl-worker` and `kbl-escalate`, as one text for the server's instructions.
    pub(crate) fn instructions(&self) -> String {
        self.skills
            .iter()
            .map(|p| p.text.trim_end())
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// The skills, as the first claim reply carries them.
    pub(crate) fn skills_json(&self) -> Value {
        Value::Array(self.skills.iter().map(Procedure::json).collect())
    }

    /// The name and revision for each kind, as `work_next` sends them so the
    /// tracker records the one a claim was made under.
    pub(crate) fn wire(&self) -> Value {
        Value::Object(
            self.by_kind
                .iter()
                .map(|(k, p)| {
                    (
                        (*k).to_owned(),
                        json!({ "name": p.name, "revision": p.revision }),
                    )
                })
                .collect(),
        )
    }
}

#[cfg(test)]
mod tests;
