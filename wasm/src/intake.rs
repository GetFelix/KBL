//! The intake rule checks from `kbl-core`, for the dashboard's Sources view.
//!
//! The page runs the same checks the tracker runs before it writes a
//! `rules_set`, `sources_connected` or `rules_template_set`, so a form shows
//! the refusal, in the same words, before anything is sent. Each call takes
//! and answers JSON text and never throws: bad JSON is a finding like any other.

use kbl_core::intake::{
    check_template, read_only_problem, resolve_rules, rule_findings, source_repo,
};
use serde_json::{Map, Value, json};
use wasm_bindgen::prelude::*;

fn parse(what: &str, text: &str) -> Result<Value, String> {
    serde_json::from_str(text).map_err(|e| format!("{what} are not valid JSON: {e}"))
}

fn list(what: &str, text: &str) -> Result<Vec<Value>, String> {
    match parse(what, text)? {
        Value::Array(a) => Ok(a),
        _ => Err(format!("{what} are a JSON list of rules")),
    }
}

fn refused(why: String) -> String {
    json!({ "ok": false, "error": why, "findings": [] }).to_string()
}

/// A source's rules checked as the tracker checks them for `vendor`'s
/// `source` at `level` (`read` or `write`): `template_json` is the named
/// template's rules, or empty for none; `overrides_json` an object set on
/// each of its rules; `rules_json` the source's own list. Answers
/// `{ok, error?, effective?, findings}`: `effective` is the rules as the
/// worker reads them, `findings` the warnings `kbl-ingest check` would add.
#[wasm_bindgen]
pub fn check_source_rules(
    vendor: &str,
    source: &str,
    level: &str,
    template_json: &str,
    overrides_json: &str,
    rules_json: &str,
) -> String {
    let checked = (|| {
        let template = match template_json.trim() {
            "" => None,
            t => Some(list("the template's rules", t)?),
        };
        let overrides = match overrides_json.trim() {
            "" => Map::new(),
            t => match parse("overrides", t)? {
                Value::Object(m) => m,
                _ => return Err("overrides are a JSON object of rule fields".into()),
            },
        };
        let rules = match rules_json.trim() {
            "" => Vec::new(),
            t => list("rules", t)?,
        };
        let (effective, parsed) =
            resolve_rules(vendor, source, template.as_deref(), &overrides, &rules)?;
        if level != "write"
            && let Some(why) = read_only_problem(&parsed)
        {
            return Err(why);
        }
        Ok::<_, String>((effective, parsed))
    })();
    match checked {
        Ok((effective, parsed)) => json!({
            "ok": true,
            "effective": effective,
            "findings": rule_findings(vendor, &parsed),
        })
        .to_string(),
        Err(why) => refused(why),
    }
}

/// A rule list checked as a template: no rule names a `repo`. Answers
/// `{ok, error?, findings}`. A template's vendor checks run when a source
/// names it, through [`check_source_rules`].
#[wasm_bindgen]
pub fn check_template_rules(rules_json: &str) -> String {
    let rules = match list("rules", rules_json) {
        Ok(r) => r,
        Err(why) => return refused(why),
    };
    match check_template(&rules) {
        Ok(()) => json!({ "ok": true, "findings": [] }).to_string(),
        Err(why) => refused(why),
    }
}

/// Why `source` is not a source id for `vendor`, or an empty string when it is.
#[wasm_bindgen]
pub fn source_id_problem(vendor: &str, source: &str) -> String {
    source_repo(vendor, source).err().unwrap_or_default()
}
