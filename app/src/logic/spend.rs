//! What claims cost, for the Spend page, and every model's prices, for the Prices page. The
//! numbers are the fold's `spend` and nothing is estimated here. Ported from
//! the TypeScript page's `spend.ts`.

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;
use serde_json::{Value, json};

use super::count;
use super::numbers::dollars;
use super::writes::{Request, parse_date, utc_day_ms};
use crate::model::ItemRow;

/// The fold's spend, in millionths of a dollar.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct Spend {
    pub total_micros: f64,
    /// Per root, over the root and everything under it.
    pub by_root: BTreeMap<String, f64>,
    /// Reviews only, per the reviewer tier each one asked for.
    pub by_review_tier: BTreeMap<String, f64>,
    /// Per `source:repo` of the item's root.
    pub by_repo: BTreeMap<String, f64>,
    /// Usage per model and what its priced part cost. The total is more than their sum by floors.
    pub by_model: BTreeMap<String, ModelSpend>,
    /// The units of models whose usage has no price yet.
    pub unpriced: Vec<ModelUnit>,
    /// Every price set, by model, unit and start.
    pub prices: Vec<PriceEntry>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
pub struct ModelUnit {
    pub model: String,
    pub unit: PriceUnit,
}

#[derive(Clone, Debug, Deserialize, PartialEq)]
pub struct PriceEntry {
    pub model: String,
    pub unit: PriceUnit,
    pub price_micros: f64,
    /// When it starts, in milliseconds since the epoch.
    pub effective_from_ms: f64,
    /// The vendor day an import copied it from; absent for a price a person typed.
    #[serde(default)]
    pub as_of: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[serde(rename_all = "snake_case")]
pub enum PriceUnit {
    Input,
    Output,
    CacheRead,
    CacheWrite,
    Aic,
}

impl PriceUnit {
    pub const TOKENS: [PriceUnit; 4] = [
        PriceUnit::Input,
        PriceUnit::Output,
        PriceUnit::CacheRead,
        PriceUnit::CacheWrite,
    ];

    pub fn key(self) -> &'static str {
        match self {
            PriceUnit::Input => "input",
            PriceUnit::Output => "output",
            PriceUnit::CacheRead => "cache_read",
            PriceUnit::CacheWrite => "cache_write",
            PriceUnit::Aic => "aic",
        }
    }

    /// The unit's name in a table, such as `Cache read`.
    pub fn name(self) -> &'static str {
        match self {
            PriceUnit::Input => "Input",
            PriceUnit::Output => "Output",
            PriceUnit::CacheRead => "Cache read",
            PriceUnit::CacheWrite => "Cache write",
            PriceUnit::Aic => "AI credits",
        }
    }

    /// What a price is per, such as `million input tokens` or `AI credit`.
    pub fn per(self) -> &'static str {
        match self {
            PriceUnit::Input => "million input tokens",
            PriceUnit::Output => "million output tokens",
            PriceUnit::CacheRead => "million cache read tokens",
            PriceUnit::CacheWrite => "million cache write tokens",
            PriceUnit::Aic => "AI credit",
        }
    }

    fn order(self) -> usize {
        self as usize
    }
}

/// One model's usage; `aic_milli` is thousandths of an AI credit.
#[derive(Clone, Debug, Default, Deserialize, PartialEq)]
#[serde(default)]
pub struct ModelSpend {
    pub input: f64,
    pub output: f64,
    pub cache_read: f64,
    pub cache_write: f64,
    pub aic_milli: f64,
    /// The cost of the usage that has a price.
    pub cost_micros: f64,
    /// Some of the usage has no price yet.
    pub unpriced: bool,
}

impl ModelSpend {
    fn used(&self, unit: PriceUnit) -> f64 {
        match unit {
            PriceUnit::Input => self.input,
            PriceUnit::Output => self.output,
            PriceUnit::CacheRead => self.cache_read,
            PriceUnit::CacheWrite => self.cache_write,
            PriceUnit::Aic => self.aic_milli / 1000.0,
        }
    }
}

/// The fold's spend, or None when it does not read as one.
pub fn parse_spend(json: &str) -> Option<Spend> {
    let v: Value = serde_json::from_str(json).ok()?;
    v.get("total_micros")?.as_f64()?;
    serde_json::from_value(v).ok()
}

/// A usage amount with up to three decimals and thousands separators, as the TypeScript page.
pub fn amount(x: f64) -> String {
    let r = (x * 1000.0).round() / 1000.0;
    let whole = r.trunc();
    let frac = format!("{:.3}", r - whole);
    let frac = frac.trim_start_matches('0').trim_end_matches('0');
    let frac = if frac == "." { "" } else { frac };
    format!("{}{frac}", count(whole as usize))
}

/// One line of a table: what was spent on a root, a reviewer tier or a repo.
#[derive(Clone, Debug, PartialEq)]
pub struct SpendRow {
    /// The root's id, the tier, or `source:repo`.
    pub key: String,
    pub label: String,
    /// Where the label comes from, such as the source of a repo; empty with nothing to add.
    pub hint: String,
    pub micros: f64,
    /// Whole percent of the total, never below 1 for a row that spent anything.
    pub percent: u32,
}

/// One model of the By model table. `unpriced` models show their usage and no cost.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelRow {
    pub model: String,
    /// `tokens`, `AIC`, or both.
    pub unit: String,
    pub usage: String,
    pub micros: f64,
    pub unpriced: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SpendTables {
    pub total: f64,
    pub roots: Vec<SpendRow>,
    pub tiers: Vec<SpendRow>,
    pub repos: Vec<SpendRow>,
    pub models: Vec<ModelRow>,
}

fn rows(
    map: &BTreeMap<String, f64>,
    total: f64,
    describe: impl Fn(&str) -> (String, String),
) -> Vec<SpendRow> {
    let mut out: Vec<SpendRow> = map
        .iter()
        .map(|(key, &micros)| {
            let (label, hint) = describe(key);
            let percent = if total > 0.0 && micros > 0.0 {
                ((micros / total) * 100.0).round().max(1.0) as u32
            } else {
                0
            };
            SpendRow {
                key: key.clone(),
                label,
                hint,
                micros,
                percent,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        b.micros
            .total_cmp(&a.micros)
            .then_with(|| a.key.cmp(&b.key))
    });
    out
}

fn model_row(model: &str, m: Option<&ModelSpend>, waiting: bool) -> ModelRow {
    let mut parts = Vec::new();
    let mut units = Vec::new();
    if let Some(m) = m {
        let tokens = [
            ("input", m.input),
            ("output", m.output),
            ("cache read", m.cache_read),
            ("cache write", m.cache_write),
        ];
        let used: Vec<String> = tokens
            .iter()
            .filter(|(_, n)| *n > 0.0)
            .map(|(name, n)| format!("{} {name}", amount(*n)))
            .collect();
        if !used.is_empty() {
            units.push("tokens");
            parts.push(used.join(", "));
        }
        if m.aic_milli > 0.0 {
            units.push("AIC");
            parts.push(format!("{} credits", amount(m.aic_milli / 1000.0)));
        }
    }
    ModelRow {
        model: model.to_string(),
        unit: units.join(" + "),
        usage: parts.join("; "),
        micros: m.map_or(0.0, |m| m.cost_micros),
        unpriced: waiting || m.is_some_and(|m| m.unpriced),
    }
}

/// The four tables, largest first. A root shows its title when the log has the item.
pub fn tables(s: &Spend, items: &[ItemRow]) -> SpendTables {
    let titles: BTreeMap<&str, &str> = items
        .iter()
        .map(|i| (i.id.as_str(), i.title.as_str()))
        .collect();
    let total = s.total_micros;
    let waiting: BTreeSet<&str> = s.unpriced.iter().map(|u| u.model.as_str()).collect();
    let names: BTreeSet<&str> = s
        .by_model
        .keys()
        .map(String::as_str)
        .chain(waiting.iter().copied())
        .collect();
    let mut models: Vec<ModelRow> = names
        .into_iter()
        .map(|n| model_row(n, s.by_model.get(n), waiting.contains(n)))
        .collect();
    models.sort_by(|a, b| {
        b.micros
            .total_cmp(&a.micros)
            .then_with(|| a.model.cmp(&b.model))
    });
    SpendTables {
        total,
        roots: rows(&s.by_root, total, |id| match titles.get(id) {
            Some(t) => (t.to_string(), id.to_string()),
            None => (id.to_string(), String::new()),
        }),
        tiers: rows(&s.by_review_tier, total, |t| (t.to_string(), String::new())),
        repos: rows(&s.by_repo, total, |k| match k.split_once(':') {
            Some((source, repo)) => (repo.to_string(), source.to_string()),
            None => (k.to_string(), String::new()),
        }),
        models,
    }
}

/// A price older than this many days gets a "check pricing" hint.
pub const DEFAULT_PRICE_AGE_DAYS: u32 = 90;
const DAY_MS: f64 = 86_400_000.0;
/// A day this close to now (or past) is written as now, as the import does.
const NOW_MARGIN_MS: f64 = 10.0 * 60.0 * 1000.0;

/// The age in days from the address's `price_age_days`, or the default.
pub fn price_age_days(raw: Option<&str>) -> u32 {
    raw.filter(|r| !r.is_empty() && r.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|r| r.parse().ok())
        .filter(|n| *n > 0)
        .unwrap_or(DEFAULT_PRICE_AGE_DAYS)
}

/// `YYYY-MM-DD` as milliseconds at 00:00 UTC, or None when it is not a real day.
pub fn day_ms(day: &str) -> Option<f64> {
    let b = day.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let (y, m, d) = parse_date(day)?;
    let ms = utc_day_ms(y, m, d);
    (utc_day(ms) == day).then_some(ms)
}

/// Milliseconds as the UTC day `YYYY-MM-DD`.
pub fn utc_day(ms: f64) -> String {
    super::activity::abs_time(ms)[..10].to_string()
}

fn key(model: &str, unit: PriceUnit) -> (String, PriceUnit) {
    (model.to_string(), unit)
}

/// The price in effect at `now` for each model and unit: the latest entry that has started.
pub fn in_effect(s: &Spend, now: f64) -> BTreeMap<(String, PriceUnit), PriceEntry> {
    let mut out: BTreeMap<(String, PriceUnit), PriceEntry> = BTreeMap::new();
    for p in &s.prices {
        let k = key(&p.model, p.unit);
        let held = out.get(&k).map_or(-1.0, |e| e.effective_from_ms);
        if p.effective_from_ms <= now && p.effective_from_ms >= held {
            out.insert(k, p.clone());
        }
    }
    out
}

/// When a price was current: the vendor day an import copied it from, else when it started.
pub fn priced_at(p: &PriceEntry) -> f64 {
    p.as_of
        .as_deref()
        .and_then(day_ms)
        .unwrap_or(p.effective_from_ms)
}

/// Where a price came from, in words.
pub fn source_text(p: &PriceEntry) -> String {
    match &p.as_of {
        Some(d) => format!("import, as of {d}"),
        None => "person".into(),
    }
}

/// The models whose oldest price in effect was current more than `age_days` ago, each with
/// that age in whole days. Only a hint: nothing is blocked.
pub fn stale_prices(s: &Spend, now: f64, age_days: u32) -> BTreeMap<String, i64> {
    let mut out = BTreeMap::new();
    for p in in_effect(s, now).values() {
        let age = ((now - priced_at(p)) / DAY_MS).floor() as i64;
        if age > i64::from(age_days) && age > out.get(&p.model).copied().unwrap_or(-1) {
            out.insert(p.model.clone(), age);
        }
    }
    out
}

/// The prices a model has in effect, as `input $3.00 / output $15.00`, for the hint.
pub fn price_text(s: &Spend, model: &str, now: f64) -> String {
    in_effect(s, now)
        .values()
        .filter(|p| p.model == model)
        .map(|p| {
            format!(
                "{} {}",
                p.unit.name().to_lowercase(),
                dollars(p.price_micros)
            )
        })
        .collect::<Vec<_>>()
        .join(" / ")
}

/// One unit of one model on the Prices page. Only recorded fields: nothing here is a guess.
#[derive(Clone, Debug, PartialEq)]
pub struct PriceRow {
    pub model: String,
    pub unit: PriceUnit,
    pub current: Option<PriceEntry>,
    /// Set for later, soonest first.
    pub scheduled: Vec<PriceEntry>,
    /// Usage accrued in this unit: tokens, or credits for `aic`.
    pub usage: f64,
    /// Usage of this unit is waiting for a price.
    pub waiting: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct PriceModel {
    pub model: String,
    pub rows: Vec<PriceRow>,
    /// Every price set for the model, oldest start first.
    pub history: Vec<PriceEntry>,
}

/// Every model seen in recorded usage or given a price, with its units. The token units always
/// show so any of them can be priced; credits show when used or priced.
pub fn price_models(s: &Spend, now: f64) -> Vec<PriceModel> {
    let current = in_effect(s, now);
    let waiting: BTreeSet<(String, PriceUnit)> =
        s.unpriced.iter().map(|u| key(&u.model, u.unit)).collect();
    let names: BTreeSet<&str> = s
        .by_model
        .keys()
        .map(String::as_str)
        .chain(s.unpriced.iter().map(|u| u.model.as_str()))
        .chain(s.prices.iter().map(|p| p.model.as_str()))
        .collect();
    names
        .into_iter()
        .map(|model| {
            let m = s.by_model.get(model);
            let mine: Vec<&PriceEntry> = s.prices.iter().filter(|p| p.model == model).collect();
            let mut units = PriceUnit::TOKENS.to_vec();
            if m.is_some_and(|m| m.used(PriceUnit::Aic) > 0.0)
                || mine.iter().any(|p| p.unit == PriceUnit::Aic)
                || waiting.contains(&key(model, PriceUnit::Aic))
            {
                units.push(PriceUnit::Aic);
            }
            let rows = units
                .into_iter()
                .map(|unit| {
                    let mut scheduled: Vec<PriceEntry> = mine
                        .iter()
                        .filter(|p| p.unit == unit && p.effective_from_ms > now)
                        .map(|p| (*p).clone())
                        .collect();
                    scheduled.sort_by(|a, b| a.effective_from_ms.total_cmp(&b.effective_from_ms));
                    PriceRow {
                        model: model.to_string(),
                        unit,
                        current: current.get(&key(model, unit)).cloned(),
                        scheduled,
                        usage: m.map_or(0.0, |m| m.used(unit)),
                        waiting: waiting.contains(&key(model, unit)),
                    }
                })
                .collect();
            let mut history: Vec<PriceEntry> = mine.into_iter().cloned().collect();
            history.sort_by(|a, b| {
                a.effective_from_ms
                    .total_cmp(&b.effective_from_ms)
                    .then_with(|| a.unit.order().cmp(&b.unit.order()))
            });
            PriceModel {
                model: model.to_string(),
                rows,
                history,
            }
        })
        .collect()
}

/// The price typed in dollars as micros, or why it cannot be. 0 is a price.
pub fn parse_dollars(text: &str) -> Result<f64, String> {
    let text = text.trim();
    let (whole, frac) = text.split_once('.').unwrap_or((text, ""));
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    if !digits(whole) || (text.contains('.') && (!digits(frac) || frac.len() > 6)) {
        return Err("Type the price in dollars, such as 3 or 0.25.".into());
    }
    let too_large = || "That price is too large.".to_string();
    let whole: u64 = whole.parse().map_err(|_| too_large())?;
    let frac: u64 = format!("{frac:0<6}").parse().unwrap_or(0);
    let micros = whole
        .checked_mul(1_000_000)
        .and_then(|w| w.checked_add(frac))
        .filter(|m| *m < (1u64 << 53))
        .ok_or_else(too_large)?;
    Ok(micros as f64)
}

/// When a price typed with this optional UTC day starts: the day if it has not come, else now.
pub fn price_start(from: &str, now: f64) -> Option<f64> {
    let from = from.trim();
    if from.is_empty() {
        return Some(now);
    }
    let ms = day_ms(from)?;
    Some(if ms > now + NOW_MARGIN_MS { ms } else { now })
}

/// The price a new one would replace: the one in effect when it starts.
pub fn replaced_price(
    s: &Spend,
    model: &str,
    unit: PriceUnit,
    from: &str,
    now: f64,
) -> Option<PriceEntry> {
    let at = price_start(from, now).unwrap_or(now);
    let mut out: Option<&PriceEntry> = None;
    for p in &s.prices {
        if p.model == model
            && p.unit == unit
            && p.effective_from_ms <= at
            && p.effective_from_ms >= out.map_or(-1.0, |o| o.effective_from_ms)
        {
            out = Some(p);
        }
    }
    out.cloned()
}

/// Whether two answers to "what would this replace" are the same price.
pub fn same_price(a: Option<&PriceEntry>, b: Option<&PriceEntry>) -> bool {
    match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => {
            a.price_micros == b.price_micros && a.effective_from_ms == b.effective_from_ms
        }
        _ => false,
    }
}

/// The `POST /v1/work/prices` request for a price typed in dollars, or why it cannot be sent.
/// A day that has not come is sent as a price for later; a past or near day means now.
/// `replaced` goes as `expected_price`, so the tracker refuses if someone set one since.
pub fn price_request(
    model: &str,
    unit: PriceUnit,
    text: &str,
    from: &str,
    now: f64,
    replaced: Option<&PriceEntry>,
) -> Result<Request, String> {
    let micros = parse_dollars(text)?;
    let mut body = json!({ "model": model, "unit": unit.key(), "price_micros": micros as u64 });
    let from = from.trim();
    if !from.is_empty() {
        let ms = day_ms(from).ok_or("Type the day as YYYY-MM-DD, such as 2026-12-01.")?;
        if ms > now + NOW_MARGIN_MS {
            body["effective_from_ms"] = json!(ms as u64);
        }
    }
    body["expected_price"] = match replaced {
        Some(r) => {
            json!({ "price_micros": r.price_micros as u64, "since_ms": r.effective_from_ms as u64 })
        }
        None => json!({ "none": true }),
    };
    Ok(Request {
        path: "/v1/work/prices".into(),
        body,
        note: None,
        then: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(unit: PriceUnit, micros: f64, from: f64, as_of: Option<&str>) -> PriceEntry {
        PriceEntry {
            model: "m".into(),
            unit,
            price_micros: micros,
            effective_from_ms: from,
            as_of: as_of.map(str::to_string),
        }
    }

    fn spend() -> Spend {
        parse_spend(
            &json!({
                "total_micros": 10_000_000.0,
                "by_root": { "a": 7_000_000.0, "b": 3_000_000.0, "c": 0.0 },
                "by_review_tier": {},
                "by_repo": { "github:GetFelix/KBL": 10_000_000.0 },
                "by_model": { "m": { "input": 1500.0, "output": 20.0, "cache_read": 0.0, "cache_write": 0.0,
                    "aic_milli": 2500.0, "cost_micros": 9_000_000.0, "unpriced": false } },
                "unpriced": [{ "model": "n", "unit": "output" }],
                "prices": [
                    { "model": "m", "unit": "input", "price_micros": 3_000_000.0, "effective_from_ms": 0.0, "as_of": "2025-01-01" },
                    { "model": "m", "unit": "input", "price_micros": 2_000_000.0, "effective_from_ms": 5e12 },
                ],
            })
            .to_string(),
        )
        .unwrap()
    }

    #[test]
    fn tables_are_largest_first_with_titles_and_usage() {
        let items = vec![ItemRow {
            id: "a".into(),
            title: "Alpha".into(),
            ..ItemRow::default()
        }];
        let t = tables(&spend(), &items);
        assert_eq!(t.roots[0].key, "a");
        assert_eq!(
            (t.roots[0].percent, t.roots[1].percent, t.roots[2].percent),
            (70, 30, 0)
        );
        assert_eq!(
            (t.roots[0].label.as_str(), t.roots[0].hint.as_str()),
            ("Alpha", "a")
        );
        assert_eq!(t.roots[1].hint, "");
        assert_eq!(
            (t.repos[0].label.as_str(), t.repos[0].hint.as_str()),
            ("GetFelix/KBL", "github")
        );
        assert_eq!(t.models[0].unit, "tokens + AIC");
        assert_eq!(t.models[0].usage, "1,500 input, 20 output; 2.5 credits");
        assert!(t.models[1].unpriced && t.models[1].model == "n");
        assert_eq!(amount(1234.5678), "1,234.568");
    }

    #[test]
    fn prices_in_effect_scheduled_and_stale() {
        let s = spend();
        let now = 1.8e12;
        let pm = price_models(&s, now);
        assert_eq!(
            pm.iter().map(|p| p.model.as_str()).collect::<Vec<_>>(),
            ["m", "n"]
        );
        let input = &pm[0].rows[0];
        assert_eq!(input.current.as_ref().unwrap().price_micros, 3_000_000.0);
        assert_eq!(input.scheduled.len(), 1);
        assert_eq!(pm[0].rows.len(), 5, "credits show when used");
        assert!(pm[1].rows[1].waiting);
        assert!(stale_prices(&s, now, 90).contains_key("m"));
        assert_eq!(price_text(&s, "m", now), "input $3.00");
        assert_eq!(
            source_text(&entry(PriceUnit::Input, 1.0, 0.0, None)),
            "person"
        );
        assert_eq!(price_age_days(Some("30")), 30);
        assert_eq!(price_age_days(Some("x")), 90);
    }

    #[test]
    fn a_price_request_says_what_it_replaces() {
        assert_eq!(parse_dollars("3"), Ok(3_000_000.0));
        assert_eq!(parse_dollars("0.25"), Ok(250_000.0));
        assert!(parse_dollars("1.1234567").is_err());
        assert!(parse_dollars("-1").is_err());
        assert!(parse_dollars("$3").is_err());
        assert_eq!(day_ms("1970-01-02"), Some(86_400_000.0));
        assert_eq!(day_ms("2025-02-30"), None);
        let s = spend();
        let now = 1.8e12;
        let old = replaced_price(&s, "m", PriceUnit::Input, "", now);
        let r = price_request("m", PriceUnit::Input, "4", "", now, old.as_ref()).unwrap();
        assert_eq!(r.path, "/v1/work/prices");
        assert_eq!(
            r.body["expected_price"],
            json!({ "price_micros": 3_000_000, "since_ms": 0 })
        );
        assert!(r.body.get("effective_from_ms").is_none());
        let later = price_request("n", PriceUnit::Output, "1", "2099-01-01", now, None).unwrap();
        assert!(later.body["effective_from_ms"].is_u64());
        assert_eq!(later.body["expected_price"], json!({ "none": true }));
        assert!(price_request("n", PriceUnit::Output, "1", "soon", now, None).is_err());
        let a = entry(PriceUnit::Input, 1.0, 2.0, None);
        assert!(same_price(Some(&a), Some(&a.clone())) && same_price(None, None));
        assert!(!same_price(Some(&a), None));
    }
}
