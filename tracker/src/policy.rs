//! The triage acceptance policy, read from the file `KBL_TRIAGE_POLICY_FILE`
//! names. The policy itself is in core (`kbl_core::triage_policy`), so a
//! policy replay reads a candidate exactly as the tracker reads its own.

use std::path::Path;

use anyhow::{Context, Result};

pub(crate) use kbl_core::triage_policy::TriagePolicy;

/// Reads the policy file: `{"rules": [{"name": ..., ...}]}`.
pub(crate) fn load(path: &Path) -> Result<TriagePolicy> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("read the triage policy {}", path.display()))?;
    TriagePolicy::parse(&text)
        .map_err(anyhow::Error::msg)
        .with_context(|| format!("parse the triage policy {}", path.display()))
}

#[cfg(test)]
mod tests;
