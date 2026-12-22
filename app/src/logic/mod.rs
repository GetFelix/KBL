//! The page's logic, ported from the TypeScript page's modules of the same names. Pure: no
//! views and no clock of its own, so the tests pin every word and order.

pub mod activity;
pub mod admission;
pub mod advice;
pub mod api_form;
#[cfg(feature = "native")]
pub mod app_sign_in;
pub mod arch;
pub mod card;
pub mod charts;
pub mod code;
pub mod decisions;
pub mod doc_editor;
pub mod feature_docs;
pub mod feature_forms;
pub mod feature_graph;
pub mod features;
pub mod first_import;
pub mod flow;
pub mod group_by;
pub mod handoff;
pub mod header;
pub mod home;
pub mod inbox;
pub mod incidents;
pub mod keys;
pub mod lanes;
pub mod list;
pub mod markdown;
pub mod metrics;
pub mod model_form;
pub mod moving;
pub mod numbers;
pub mod overlap;
pub mod palette;
pub mod plain;
pub mod pools;
pub mod projects;
pub mod replay;
pub mod retro;
pub mod scorecard;
pub mod seen;
pub mod signin;
pub mod sources;
pub mod sources_form;
pub mod spec_marks;
pub mod spend;
pub mod stages;
pub mod story;
pub mod structure;
pub mod system;
pub mod tail;
pub mod theme;
pub mod views;
pub mod work_map;
pub mod workers;
pub mod writes;

/// `n one` or `n many`, as the page counts things.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", count(n), if n == 1 { one } else { many })
}

/// A count with thousands separated by commas, as `toLocaleString('en-US')` writes it.
pub fn count(n: usize) -> String {
    let s = n.to_string();
    let mut out = String::with_capacity(s.len() + s.len() / 3);
    for (i, c) in s.chars().enumerate() {
        if i > 0 && (s.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// Compares two ids as JavaScript's `localeCompare` does for the ASCII ids the log holds.
/// Byte order is enough for them and gives every reader the same order.
pub fn by_id(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}
