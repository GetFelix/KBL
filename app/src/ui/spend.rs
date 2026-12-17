//! The Spend page: what claims cost per root, reviewer tier, repo and model, from the fold's
//! derived costs. The total is a lower bound and the page says so. Units waiting for a price
//! can be priced here by a signed-in person; a price already in effect is changed on Prices.

use dioxus::prelude::*;

use super::Top;
use crate::app::{self, Store, signed_in};
use crate::logic::numbers::dollars;
use crate::logic::spend::{
    ModelRow, ModelUnit, SpendRow, price_age_days, price_text, stale_prices, tables,
};
use crate::logic::views::View;

#[component]
pub fn SpendPage() -> Element {
    let store: Store = use_context();
    let spend = app::spend(store);
    let items = store
        .snap
        .read()
        .as_ref()
        .map(|s| s.items.clone())
        .unwrap_or_default();
    let now = *store.now.read();
    // How old a price may be before the table says so: `?price_age_days=` in the link the page
    // opened with, as on the TypeScript page.
    let age_days = use_hook(|| {
        let q = crate::logic::views::parse_query(&crate::net::opened_with());
        price_age_days(
            q.iter()
                .find(|(k, _)| k == "price_age_days")
                .map(|(_, v)| v.as_str()),
        )
    });
    rsx! {
        Top {
            title: "Spend".to_string(),
            sub: "What claims cost, per root, reviewer tier, repo and model. Nothing here is estimated.".to_string(),
        }
        match spend {
            None => rsx! {
                section { class: "surface later",
                    p { class: "title", "No spend yet" }
                    p { class: "note", "Still reading the history. Spend appears when it is loaded." }
                }
            },
            Some(s) => {
                let t = tables(&s, &items);
                let stale = stale_prices(&s, now, age_days);
                let models: Vec<(ModelRow, Option<String>)> = t
                    .models
                    .iter()
                    .map(|m| {
                        let hint = stale.get(&m.model).map(|age| {
                            format!("Priced {age} days ago: {}", price_text(&s, &m.model, now))
                        });
                        (m.clone(), hint)
                    })
                    .collect();
                rsx! {
                    div { class: "grid spend",
                        section { class: "surface span-4 hero", "data-hero": "primary",
                            div { class: "label", "Spent on claims" }
                            div { class: "big", "{dollars(t.total)}" }
                            p { class: "foot",
                                "A lower bound: lapsed claims and unpriced models are charged only the cost floor, a minimum charge per claim, and reported usage is the agent's own word."
                            }
                        }
                        section { class: "surface span-8",
                            div { class: "row",
                                span { class: "title", "By model" }
                                button {
                                    class: "btn small",
                                    r#type: "button",
                                    onclick: move |_| app::open_view(store, View::Prices),
                                    "Models and prices"
                                }
                            }
                            Models { rows: models }
                        }
                        if !s.unpriced.is_empty() {
                            Waiting { units: s.unpriced.clone() }
                        }
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Per root" } }
                            Shares { first: "Root", rows: t.roots.clone(), empty: "No claim has recorded a cost yet.", items: true }
                        }
                        section { class: "surface span-6",
                            div { class: "row", span { class: "title", "Per repo" } }
                            Shares { first: "Repo", rows: t.repos.clone(), empty: "No repo has recorded a cost yet.", items: false }
                            div { class: "row", span { class: "title sub-title", "Per reviewer tier (reviews only)" } }
                            Shares { first: "Tier", rows: t.tiers.clone(), empty: "No review has recorded a cost yet.", items: false }
                        }
                    }
                    p { class: "note spend-foot",
                        "The total can be more than the By model costs: each claim is charged at least the cost floor, and models without a price are charged only that."
                    }
                }
            }
        }
    }
}

/// A table of what each root, repo or tier spent, with its share drawn as a bar.
#[component]
fn Shares(first: &'static str, rows: Vec<SpendRow>, empty: &'static str, items: bool) -> Element {
    let store: Store = use_context();
    let mut all = use_signal(|| false);
    if rows.is_empty() {
        return rsx! { p { class: "note", "{empty}" } };
    }
    let total = rows.len();
    let cut = !*all.read() && total > SHOWN;
    let rows: Vec<SpendRow> = if cut {
        rows.into_iter().take(SHOWN).collect()
    } else {
        rows
    };
    rsx! {
        div { class: "table-wrap",
            table { class: "numbers shares",
                thead {
                    tr {
                        th { scope: "col", "{first}" }
                        th { scope: "col", "Spent" }
                        th { scope: "col", "Share" }
                    }
                }
                tbody {
                    for r in rows {
                        tr { key: "{r.key}",
                            th { scope: "row",
                                if items {
                                    button {
                                        class: "link",
                                        r#type: "button",
                                        onclick: {
                                            let id = r.key.clone();
                                            move |_| app::open_item(store, Some(id.clone()))
                                        },
                                        "{r.label}"
                                    }
                                } else {
                                    "{r.label}"
                                }
                                if !r.hint.is_empty() {
                                    span { class: "hint", " {r.hint}" }
                                }
                            }
                            td { "{dollars(r.micros)}" }
                            td { class: "share",
                                svg {
                                    class: "share-bar",
                                    view_box: "0 0 100 6",
                                    width: "64",
                                    height: "6",
                                    preserve_aspect_ratio: "none",
                                    "aria-hidden": "true",
                                    rect { class: "track", x: "0", y: "0", width: "100", height: "6", rx: "3" }
                                    rect { class: "fill", x: "0", y: "0", width: "{r.percent}", height: "6", rx: "3" }
                                }
                                span { "{r.percent}%" }
                            }
                        }
                    }
                }
            }
        }
        if total > SHOWN {
            button {
                class: "btn small ghost more",
                r#type: "button",
                aria_expanded: if cut { "false" } else { "true" },
                onclick: move |_| all.toggle(),
                if cut { "Show all {total}" } else { "Show the largest {SHOWN}" }
            }
        }
    }
}

/// Rows a share table shows before "Show all": the largest, since it is sorted by spend.
const SHOWN: usize = 10;

#[component]
fn Models(rows: Vec<(ModelRow, Option<String>)>) -> Element {
    if rows.is_empty() {
        return rsx! { p { class: "note", "No claim has reported usage yet." } };
    }
    rsx! {
        div { class: "table-wrap",
            table { class: "numbers models",
                thead {
                    tr {
                        th { scope: "col", "Model" }
                        th { scope: "col", "Unit" }
                        th { scope: "col", "Usage" }
                        th { scope: "col", "Cost" }
                    }
                }
                tbody {
                    for (r , stale) in rows {
                        tr { key: "{r.model}",
                            th { scope: "row",
                                span { class: "mono", "{r.model}" }
                                if let Some(why) = stale {
                                    span { class: "chip stale-price", "data-tone": "watch", title: "{why}", "Check pricing" }
                                }
                            }
                            td { "{r.unit}" }
                            td { class: "usage", if r.usage.is_empty() { "none" } else { "{r.usage}" } }
                            td {
                                if r.unpriced {
                                    if r.micros > 0.0 {
                                        "{dollars(r.micros)} + "
                                    }
                                    span { class: "unpriced", "unpriced" }
                                } else {
                                    "{dollars(r.micros)}"
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// Units of models that wait for a price: not a Needs-you item, and nothing is blocked. A person
/// signed in can price each one here; a price already in effect is never touched from here.
#[component]
fn Waiting(units: Vec<ModelUnit>) -> Element {
    let store: Store = use_context();
    let status = use_signal(String::new);
    let can = signed_in(store).is_some();
    rsx! {
        section { class: "surface span-12 waiting-price", aria_labelledby: "spend-waiting",
            div { class: "row",
                span { class: "title", id: "spend-waiting", "Waiting for a price" }
                span { class: "chip", "data-tone": "watch", "{units.len()}" }
            }
            p { class: "note",
                "Work goes on. Until a price is set these are charged the cost floor only; a price set now prices the usage that waited."
            }
            ul { class: "price-list",
                for u in units {
                    li { key: "{u.model}-{u.unit.key()}",
                        span { class: "price-model",
                            span { class: "mono", "{u.model}" }
                            span { class: "hint", " {u.unit.name()}" }
                        }
                        if can {
                            WaitingForm { unit: u.clone(), status }
                        } else {
                            span { class: "note", "Sign in to the tracker to set a price." }
                        }
                    }
                }
            }
            p { class: "note", role: "status", "{status}" }
        }
    }
}

#[component]
fn WaitingForm(unit: ModelUnit, status: Signal<String>) -> Element {
    let store: Store = use_context();
    let mut price = use_signal(String::new);
    let mut busy = use_signal(|| false);
    let label = format!("Dollars per {} for {}", unit.unit.per(), unit.model);
    let place = format!("$ per {}", unit.unit.per());
    rsx! {
        form {
            class: "price-form",
            onsubmit: move |e| {
                e.prevent_default();
                let u = unit.clone();
                let text = price.peek().clone();
                busy.set(true);
                spawn(async move {
                    let why = app::set_price(store, u.model.clone(), u.unit, text, String::new(), None).await;
                    busy.set(false);
                    status
                        .set(
                            why
                                .unwrap_or_else(|| {
                                    format!("Price set for {}, {}.", u.model, u.unit.name().to_lowercase())
                                }),
                        );
                });
            },
            input {
                r#type: "text",
                inputmode: "decimal",
                size: "8",
                aria_label: "{label}",
                placeholder: "0.00",
                value: "{price}",
                oninput: move |e| price.set(e.value()),
            }
            span { class: "hint", "{place}" }
            button { class: "btn small", r#type: "submit", disabled: *busy.read(), "Set price" }
        }
    }
}
