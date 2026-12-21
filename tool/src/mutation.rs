//! `kbl-tool mutation-gate`: whether a mutation tool's report scores at least
//! a minimum. The repo runs the tool over its changed lines and CI reports the
//! exit status (docs/work-tracker.md#verified-tests).

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::Args;
use serde_json::Value;

#[derive(Args)]
pub(crate) struct MutationArgs {
    /// The lowest score that passes, from 0 to 1.
    #[arg(long, default_value_t = 0.6)]
    min: f64,
    /// cargo-mutants' `outcomes.json`, a Stryker JSON report, mutmut's
    /// `mutmut-cicd-stats.json` or PIT's `mutations.xml`.
    #[arg(long)]
    report: PathBuf,
}

/// The mutants a test caught and those none did. Mutants that did not build
/// or were skipped are in neither.
#[derive(Debug, Default, PartialEq, Eq)]
struct Tally {
    caught: u64,
    missed: u64,
}

impl Tally {
    /// 1 when there was nothing to mutate.
    fn score(&self) -> f64 {
        let all = self.caught + self.missed;
        if all == 0 {
            1.0
        } else {
            self.caught as f64 / all as f64
        }
    }
}

pub(crate) fn run(args: MutationArgs) -> Result<()> {
    if !(0.0..=1.0).contains(&args.min) {
        bail!("--min is a number from 0 to 1");
    }
    let text = std::fs::read_to_string(&args.report)
        .with_context(|| format!("reading {}", args.report.display()))?;
    let tally = read(&text)?;
    let line = format!(
        "Mutation score {:.2}: {} caught, {} missed; the minimum is {:.2}.",
        tally.score(),
        tally.caught,
        tally.missed,
        args.min
    );
    println!("{line}");
    if let Some(path) = std::env::var_os("GITHUB_STEP_SUMMARY") {
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .append(true)
            .create(true)
            .open(path)?;
        writeln!(file, "{line}")?;
    }
    if tally.score() < args.min {
        bail!("the mutation score is below the minimum");
    }
    Ok(())
}

fn read(text: &str) -> Result<Tally> {
    if text.trim_start().starts_with('<') {
        return pit(text);
    }
    let report: Value = serde_json::from_str(text).context("the report is not JSON or XML")?;
    let count = |key: &str| report[key].as_u64().unwrap_or(0);
    if report["total_mutants"].is_u64() {
        // cargo-mutants. A failed baseline or a run cut short caught nothing
        // and missed nothing, which must not read as a pass.
        let broken = report["outcomes"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|o| o["scenario"] == "Baseline" && o["summary"] != "Success");
        let done = count("caught") + count("missed") + count("timeout") + count("unviable");
        if broken || done < count("total_mutants") {
            bail!("the mutation run did not finish: its baseline failed or it was cut short");
        }
        return Ok(Tally {
            caught: count("caught") + count("timeout"),
            missed: count("missed"),
        });
    }
    if let Some(files) = report["files"].as_object() {
        // Stryker's mutation-testing report.
        let mut tally = Tally::default();
        for mutant in files
            .values()
            .flat_map(|f| f["mutants"].as_array().into_iter().flatten())
        {
            match mutant["status"].as_str() {
                Some("Killed" | "Timeout") => tally.caught += 1,
                Some("Survived" | "NoCoverage") => tally.missed += 1,
                Some("Pending") => bail!("the mutation run did not finish"),
                _ => {}
            }
        }
        return Ok(tally);
    }
    if report["killed"].is_u64() && report["survived"].is_u64() {
        // mutmut.
        if report["check_was_interrupted_by_user"]
            .as_u64()
            .unwrap_or(0)
            > 0
        {
            bail!("the mutation run did not finish");
        }
        return Ok(Tally {
            caught: count("killed") + count("timeout") + count("segfault"),
            missed: count("survived") + count("no_tests") + count("suspicious"),
        });
    }
    bail!("the report is not one of cargo-mutants, Stryker, mutmut or PIT")
}

/// PIT's XML: one `<mutation status='...'>` element per mutant.
fn pit(text: &str) -> Result<Tally> {
    if !text.contains("<mutations") {
        bail!("the XML is not a PIT report");
    }
    let mut tally = Tally::default();
    for element in text.split("<mutation ").skip(1) {
        let tag = element.split('>').next().unwrap_or_default();
        let status = tag
            .split_once("status=")
            .and_then(|(_, rest)| rest.get(1..))
            .and_then(|rest| rest.split(['\'', '"']).next());
        match status {
            Some("KILLED" | "TIMED_OUT" | "MEMORY_ERROR") => tally.caught += 1,
            Some("SURVIVED" | "NO_COVERAGE") => tally.missed += 1,
            Some(_) => {}
            None => bail!("a PIT mutation has no status"),
        }
    }
    Ok(tally)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tally(caught: u64, missed: u64) -> Tally {
        Tally { caught, missed }
    }

    #[test]
    fn each_tools_report_is_read() {
        let cargo = r#"{"total_mutants":5,"caught":2,"missed":1,"timeout":1,"unviable":1,
            "outcomes":[{"scenario":"Baseline","summary":"Success"}]}"#;
        assert_eq!(read(cargo).unwrap(), tally(3, 1));
        let stryker = r#"{"files":{"a.js":{"mutants":[{"status":"Killed"},
            {"status":"NoCoverage"},{"status":"CompileError"}]}}}"#;
        assert_eq!(read(stryker).unwrap(), tally(1, 1));
        let mutmut = r#"{"killed":3,"survived":1,"total":4}"#;
        assert_eq!(read(mutmut).unwrap(), tally(3, 1));
        let pit = "<?xml version=\"1.0\"?><mutations>\
            <mutation detected='true' status='KILLED'><a>b</a></mutation>\
            <mutation detected='false' status='SURVIVED'></mutation></mutations>";
        assert_eq!(read(pit).unwrap(), tally(1, 1));
    }

    #[test]
    fn a_run_that_did_not_finish_is_no_pass() {
        let failed =
            r#"{"total_mutants":0,"outcomes":[{"scenario":"Baseline","summary":"Failure"}]}"#;
        assert!(read(failed).is_err());
        assert!(read(r#"{"total_mutants":3,"caught":1}"#).is_err());
        assert!(read("{}").is_err());
        assert_eq!(read(r#"{"total_mutants":0}"#).unwrap().score(), 1.0);
    }
}
