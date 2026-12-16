//! The Prices page: every model seen in recorded usage with its price per unit, where the price
//! came from, what has accrued and how it changed. A signed-in person can set or change a price;
//! changing one in effect shows old to new and waits for a confirm. Only recorded fields show.

use dioxus::prelude::*;

use super::Top;
use crate::app::{self, Store, signed_in};
use crate::logic::numbers::dollars;
use crate::logic::spend::{
    PriceEntry, PriceModel, PriceRow, PriceUnit, amount, parse_dollars, price_models,
    replaced_price, same_price, source_text, utc_day,
};

#[component]
pub fn Prices() -> Element {
    let store: Store = use_context();
    let spend = app::spend(store);
    let now = *store.now.read();
    let can = signed_in(store).is_some();
    // The row being edited survives the page redrawing when the fold moves.
    let editing = use_signal(fixture_editing);
    let status = use_signal(String::new);
    rsx! {
        Top {
            title: "Models and prices".to_string(),
            sub: "Every model seen in recorded usage, priced or not. A price starts when it is set, or on the day chosen, and never changes what was already charged.".to_string(),
        }
        if !can {
            p { class: "metrics-note", "Sign in to the tracker to set or change a price." }
        }
        match spend.map(|s| price_models(&s, now)) {
            None => rsx! {
                section { class: "surface later",
                    p { class: "title", "No prices yet" }
                    p { class: "note", "Still reading the history. Prices appear when it is loaded." }
                }
            },
            Some(list) if list.is_empty() => rsx! {
                section { class: "surface later",
                    p { class: "title", "No models yet" }
                    p { class: "note", "No model has reported usage yet." }
                }
            },
            Some(list) => rsx! {
                div { class: "grid prices",
                    for pm in list {
                        ModelCard { key: "{pm.model}", pm: pm.clone(), can, editing, status }
                    }
                }
            },
        }
        p { class: "note", role: "status", "{status}" }
    }
}

/// The built-in log's `edit=MODEL:UNIT` opens that row's form, for screenshots.
fn fixture_editing() -> Option<(String, PriceUnit)> {
    #[cfg(feature = "fixture")]
    if let Some((model, unit)) = app::fixture_param("edit")
        .as_deref()
        .and_then(|e| e.split_once(':'))
    {
        let unit = PriceUnit::TOKENS
            .into_iter()
            .chain([PriceUnit::Aic])
            .find(|u| u.key() == unit)?;
        return Some((model.to_string(), unit));
    }
    None
}

fn price_cell(r: &PriceRow) -> (String, Option<&'static str>) {
    match &r.current {
        Some(p) => (
            format!("{} per {}", dollars(p.price_micros), r.unit.per()),
            None,
        ),
        None if r.waiting => ("waiting for a price".into(), Some("waiting")),
        None => ("no price".into(), Some("none")),
    }
}

fn since_cell(r: &PriceRow) -> (String, String) {
    let next = r
        .scheduled
        .iter()
        .map(|p| {
            format!(
                "then {} from {}",
                dollars(p.price_micros),
                utc_day(p.effective_from_ms)
            )
        })
        .collect::<Vec<_>>()
        .join("; ");
    (
        r.current
            .as_ref()
            .map(|p| utc_day(p.effective_from_ms))
            .unwrap_or_default(),
        next,
    )
}

#[component]
fn ModelCard(
    pm: PriceModel,
    can: bool,
    editing: Signal<Option<(String, PriceUnit)>>,
    status: Signal<String>,
) -> Element {
    let open = editing
        .read()
        .as_ref()
        .filter(|(m, _)| *m == pm.model)
        .and_then(|(_, u)| pm.rows.iter().find(|r| r.unit == *u).cloned());
    let id = format!("pm-{}", pm.model);
    rsx! {
        section { class: "surface span-12 price-card", aria_labelledby: "{id}",
            div { class: "row",
                span { class: "title mono", id: "{id}", "{pm.model}" }
                if pm.rows.iter().any(|r| r.waiting) {
                    span { class: "chip", "data-tone": "watch", "Waiting for a price" }
                }
            }
            div { class: "table-wrap",
                table { class: "numbers price-table", aria_labelledby: "{id}",
                    colgroup {
                        col { class: "unit" }
                        col { class: "price" }
                        col { class: "since" }
                        col { class: "source" }
                        col { class: "usage" }
                        col { class: "act" }
                    }
                    thead {
                        tr {
                            th { scope: "col", "Unit" }
                            th { scope: "col", "Price" }
                            th { scope: "col", "Since" }
                            th { scope: "col", "Source" }
                            th { scope: "col", "Usage" }
                            th { scope: "col", span { class: "sr-only", "Action" } }
                        }
                    }
                    tbody {
                        for r in pm.rows.iter().cloned() {
                            {
                                let (price, tone) = price_cell(&r);
                                let (since, next) = since_cell(&r);
                                let verb = if r.current.is_some() { "Change" } else { "Set" };
                                let model = pm.model.clone();
                                rsx! {
                                    tr { key: "{r.unit.key()}",
                                        th { scope: "row", "{r.unit.name()}" }
                                        td {
                                            span { class: "price", "data-state": tone, "{price}" }
                                        }
                                        td {
                                            span { class: "day", "{since}" }
                                            if !next.is_empty() {
                                                span { class: "hint", " {next}" }
                                            }
                                        }
                                        td { {r.current.as_ref().map(source_text).unwrap_or_default()} }
                                        td { class: "usage", if r.usage > 0.0 { "{amount(r.usage)}" } else { "none" } }
                                        td {
                                            if can {
                                                button {
                                                    class: "btn small ghost",
                                                    r#type: "button",
                                                    aria_label: "{verb} {r.unit.name().to_lowercase()} price for {pm.model}",
                                                    onclick: move |_| {
                                                        editing.set(Some((model.clone(), r.unit)));
                                                        status.set(String::new());
                                                    },
                                                    "{verb}"
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            if let Some(r) = open {
                PriceForm { key: "{r.unit.key()}", row: r, editing, status }
            }
            details { class: "price-history",
                summary { "History ({pm.history.len()})" }
                History { list: pm.history.clone() }
            }
        }
    }
}

#[component]
fn History(list: Vec<PriceEntry>) -> Element {
    if list.is_empty() {
        return rsx! { p { class: "note", "No price has been set for this model." } };
    }
    rsx! {
        div { class: "table-wrap",
            table { class: "numbers",
                thead {
                    tr {
                        th { scope: "col", "Starts" }
                        th { scope: "col", "Unit" }
                        th { scope: "col", "Source" }
                        th { scope: "col", "Price" }
                    }
                }
                tbody {
                    for (i , p) in list.iter().enumerate() {
                        tr { key: "{i}",
                            th { scope: "row", "{utc_day(p.effective_from_ms)}" }
                            td { "{p.unit.name()}" }
                            td { "{source_text(p)}" }
                            td { "{dollars(p.price_micros)} per {p.unit.per()}" }
                        }
                    }
                }
            }
        }
    }
}

/// Sets or changes one unit's price. The price a change replaces is the one in effect when it
/// starts, read from the newest fold; the confirm covers `asked`, so if the fold moves it before
/// Save the person is asked again.
#[component]
fn PriceForm(
    row: PriceRow,
    editing: Signal<Option<(String, PriceUnit)>>,
    status: Signal<String>,
) -> Element {
    let store: Store = use_context();
    let model = row.model.clone();
    let unit = row.unit;
    let replaced = {
        let model = model.clone();
        move |from: &str| {
            let now = *store.now.peek();
            app::spend_now(store).and_then(|s| replaced_price(&s, &model, unit, from, now))
        }
    };
    let mut price = use_signal(|| {
        #[cfg(feature = "fixture")]
        if let Some(p) = app::fixture_param("to") {
            return p;
        }
        String::new()
    });
    let mut from = use_signal(String::new);
    let mut confirm = use_signal(|| false);
    let mut asked = use_signal({
        let replaced = replaced.clone();
        move || replaced("")
    });
    let mut busy = use_signal(|| false);
    // Re-reads what a change would replace, and drops the confirm when that moved.
    let mut recheck = {
        let replaced = replaced.clone();
        move || {
            let old = replaced(&from.peek());
            if !same_price(old.as_ref(), asked.peek().as_ref()) {
                asked.set(old);
                confirm.set(false);
            }
        }
    };
    let micros = parse_dollars(&price.read()).ok();
    let shown = asked.read().clone();
    let change = match (micros, &shown) {
        (Some(m), Some(old)) => format!(
            "{} → {} per {}",
            dollars(old.price_micros),
            dollars(m),
            unit.per()
        ),
        _ => String::new(),
    };
    let ready = micros.is_some() && (shown.is_none() || *confirm.read()) && !*busy.read();
    let verb = if row.current.is_some() {
        "Change"
    } else {
        "Set"
    };
    let now_text = row.current.as_ref().map(|c| {
        format!(
            " (now {} per {}, {})",
            dollars(c.price_micros),
            unit.per(),
            source_text(c)
        )
    });
    let input_id = format!("price-{model}-{}", unit.key());
    let confirm_id = format!("{input_id}-confirm");
    rsx! {
        form {
            class: "price-edit",
            aria_label: "{verb} {unit.name().to_lowercase()} price for {model}",
            onsubmit: move |e| {
                e.prevent_default();
                let now = replaced(&from.peek());
                if !same_price(now.as_ref(), asked.peek().as_ref()) {
                    // Someone changed it after the form was drawn: show the new change and ask again.
                    status.set(match &now {
                        Some(p) => format!(
                            "The price changed to {} while this was open. Check it and confirm again.",
                            dollars(p.price_micros),
                        ),
                        None => "The price was removed while this was open. Check it and try again.".into(),
                    });
                    asked.set(now);
                    confirm.set(false);
                    return;
                }
                busy.set(true);
                let (model, text, day, seen) = (
                    model.clone(),
                    price.peek().clone(),
                    from.peek().clone(),
                    asked.peek().clone(),
                );
                spawn(async move {
                    let why = app::set_price(store, model.clone(), unit, text, day, seen).await;
                    busy.set(false);
                    match why {
                        None => {
                            status.set(format!("Price set for {model}, {}.", unit.name().to_lowercase()));
                            editing.set(None);
                        }
                        Some(why) => {
                            // A refused change is confirmed again: the price it replaces may have moved.
                            status.set(why);
                            confirm.set(false);
                        }
                    }
                });
            },
            p { class: "price-edit-title",
                "{unit.name()} price for "
                span { class: "mono", "{row.model}" }
                if let Some(t) = now_text {
                    span { class: "hint", "{t}" }
                }
            }
            div { class: "price-form",
                label { class: "field",
                    span { "Dollars per {unit.per()}" }
                    input {
                        id: "{input_id}",
                        r#type: "text",
                        inputmode: "decimal",
                        size: "10",
                        value: "{price}",
                        onmounted: move |e| async move {
                            let _ = e.data().set_focus(true).await;
                        },
                        oninput: {
                            let mut recheck = recheck.clone();
                            move |e: FormEvent| {
                                price.set(e.value());
                                recheck();
                            }
                        },
                    }
                }
                label { class: "field",
                    span { "Starts on (UTC day, optional; blank means now)" }
                    input {
                        r#type: "text",
                        size: "12",
                        placeholder: "YYYY-MM-DD",
                        value: "{from}",
                        oninput: move |e| {
                            from.set(e.value());
                            recheck();
                        },
                    }
                }
            }
            if !change.is_empty() {
                p { class: "price-change", role: "status", "{change}" }
            }
            if shown.is_some() {
                p { class: "price-confirm",
                    input {
                        r#type: "checkbox",
                        id: "{confirm_id}",
                        checked: *confirm.read(),
                        onchange: move |e| confirm.set(e.checked()),
                    }
                    label { r#for: "{confirm_id}",
                        " I am changing a price that is in effect. Usage already charged keeps its price."
                    }
                }
            }
            div { class: "btns",
                button { class: "btn primary", r#type: "submit", disabled: !ready, "{verb} price" }
                button {
                    class: "btn ghost",
                    r#type: "button",
                    onclick: move |_| {
                        editing.set(None);
                        status.set(String::new());
                    },
                    "Cancel"
                }
            }
        }
    }
}
