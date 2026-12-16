//! The page's logic, ported from the TypeScript page's modules of the same names. Pure: no
//! views and no clock of its own, so the tests pin every word and order.

pub mod activity;
pub mod card;
pub mod charts;
pub mod decisions;
pub mod group_by;
pub mod handoff;
pub mod home;
pub mod inbox;
pub mod keys;
pub mod list;
pub mod metrics;
pub mod moving;
pub mod overlap;
pub mod palette;
pub mod plain;
pub mod seen;
pub mod signin;
pub mod stages;
pub mod story;
pub mod system;
pub mod views;
pub mod workers;
pub mod writes;

/// `n one` or `n many`, as the page counts things.
pub fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Compares two ids as JavaScript's `localeCompare` does for the ASCII ids the log holds.
/// Byte order is enough for them and gives every reader the same order.
pub fn by_id(a: &str, b: &str) -> std::cmp::Ordering {
    a.cmp(b)
}
