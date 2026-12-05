use std::collections::BTreeSet;

use super::*;

fn id(s: &str) -> ItemId {
    ItemId::new(s).unwrap()
}

fn ids(list: &[&str]) -> Vec<ItemId> {
    list.iter().map(|s| id(s)).collect()
}

fn pairs(list: &[(&str, &str)]) -> Vec<(ItemId, ItemId)> {
    list.iter().map(|(a, b)| (id(a), id(b))).collect()
}

fn set(list: &[&str]) -> BTreeSet<ItemId> {
    ids(list).into_iter().collect()
}

#[test]
fn a_column_is_the_longest_chain_behind_the_item() {
    // d waits on b (one step) and on c (which waits on b): the long way sets its column.
    let l = layout(
        &ids(&["a", "b", "c", "d"]),
        &pairs(&[("a", "b"), ("b", "c"), ("c", "d"), ("a", "d")]),
    );
    let col = |s: &str| l.cells[&id(s)].col;
    assert_eq!([col("a"), col("b"), col("c"), col("d")], [0, 1, 2, 3]);
    assert_eq!(l.columns, 4);
    assert!(l.cyclic.is_empty());
}

#[test]
fn the_longest_chain_wins_whichever_prerequisite_is_visited_last() {
    // `a` is a short way to `z` and is the last root to be taken.
    let l = layout(
        &ids(&["a", "b", "c", "e", "z"]),
        &pairs(&[("a", "z"), ("b", "c"), ("c", "e"), ("e", "z")]),
    );
    assert_eq!(l.cells[&id("z")].col, 3);
}

#[test]
fn a_cycle_is_set_aside_and_the_rest_still_lays_out() {
    let l = layout(
        &ids(&["a", "b", "x", "y"]),
        &pairs(&[("a", "b"), ("x", "y"), ("y", "x")]),
    );
    assert_eq!(l.cyclic, ids(&["x", "y"]));
    assert!(l.behind_cycle.is_empty());
    assert_eq!(l.cells[&id("b")].col, 1);
    assert_eq!(l.cells.len(), 4);
}

#[test]
fn what_only_waits_on_a_cycle_is_not_on_it() {
    let l = layout(
        &ids(&["x", "y", "w", "ok"]),
        &pairs(&[("x", "y"), ("y", "x"), ("y", "w")]),
    );
    assert_eq!(l.cyclic, ids(&["x", "y"]));
    assert_eq!(l.behind_cycle, ids(&["w"]));
}

#[test]
fn rows_in_a_column_are_distinct_and_edges_to_strangers_are_ignored() {
    let l = layout(
        &ids(&["a", "b", "c"]),
        &pairs(&[("a", "b"), ("a", "c"), ("ghost", "a")]),
    );
    assert_eq!(l.cells[&id("a")].col, 0);
    let rows: BTreeSet<u32> = ["b", "c"].iter().map(|s| l.cells[&id(s)].row).collect();
    assert_eq!(rows.len(), 2);
}

#[test]
fn ordering_removes_a_crossing_the_id_order_would_draw() {
    // Sorted by id the second column is [m, n] and the edges a->n, b->m cross.
    let l = layout(
        &ids(&["a", "b", "m", "n"]),
        &pairs(&[("a", "n"), ("b", "m")]),
    );
    let row = |s: &str| l.cells[&id(s)].row;
    assert_eq!(row("a") < row("b"), row("n") < row("m"));
}

#[test]
fn the_same_input_draws_the_same_picture_whatever_came_before() {
    let nodes = ids(&["a", "b", "c", "d"]);
    let edges = pairs(&[("a", "c"), ("b", "c"), ("b", "d")]);
    let fresh = layout(&nodes, &edges);
    // Growing the graph one link at a time and arriving at the same input gives the same cells.
    let mut grown = layout(&nodes, &[]);
    for k in 1..=edges.len() {
        grown = layout(&nodes, &edges[..k]);
    }
    assert_eq!(grown, fresh);
    assert_eq!(layout(&nodes, &edges), fresh);
}

#[test]
fn layout_is_deterministic_whatever_the_input_order() {
    let edges = pairs(&[("a", "c"), ("b", "c"), ("c", "d"), ("b", "e")]);
    let one = layout(&ids(&["a", "b", "c", "d", "e"]), &edges);
    let mut rev_nodes = ids(&["a", "b", "c", "d", "e"]);
    rev_nodes.reverse();
    let mut rev_edges = edges.clone();
    rev_edges.reverse();
    assert_eq!(layout(&rev_nodes, &rev_edges), one);
}

#[test]
fn the_critical_path_is_the_longest_open_chain() {
    let open = set(&["a", "b", "c", "x", "y"]);
    let held = pairs(&[("a", "b"), ("b", "c"), ("x", "y")]);
    let r = read(&open, &held, &set(&["a", "x"]));
    assert_eq!(r.critical, ids(&["a", "b", "c"]));
}

#[test]
fn no_waiting_means_no_critical_path() {
    let r = read(&set(&["a", "b"]), &[], &set(&["a", "b"]));
    assert!(r.critical.is_empty());
    assert!(r.holds.is_empty() && r.chains.is_empty());
}

#[test]
fn holds_count_what_waits_directly_or_through_others() {
    let open = set(&["a", "b", "c", "d"]);
    let held = pairs(&[("a", "b"), ("a", "c"), ("b", "d"), ("c", "d")]);
    let r = read(&open, &held, &set(&["a"]));
    assert_eq!(r.holds[&id("a")], 3);
    assert_eq!(r.holds[&id("b")], 1);
    assert!(!r.holds.contains_key(&id("d")));
}

#[test]
fn a_chain_runs_back_to_what_holds_the_item() {
    let open = set(&["a", "b", "c", "z"]);
    let held = pairs(&[("a", "b"), ("b", "c")]);
    let r = read(&open, &held, &set(&["a", "z"]));
    assert_eq!(r.chains[&id("c")], ids(&["a", "b"]));
    assert!(!r.chains.contains_key(&id("a")));
    assert!(!r.chains.contains_key(&id("z")));
}

#[test]
fn ready_starts_with_the_critical_path_then_what_holds_most() {
    let open = set(&["a", "b", "c", "p", "q", "r", "s"]);
    // a -> b -> c is the longest chain. p holds q, r and s; z holds nothing.
    let held = pairs(&[("a", "b"), ("b", "c"), ("p", "q"), ("p", "r"), ("p", "s")]);
    let r = read(&open, &held, &set(&["p", "a", "z"]));
    assert_eq!(r.ready, ids(&["a", "p"]));
}

#[test]
fn a_finished_prerequisite_holds_nothing() {
    // b is done, so it is not in `open`, and the pair is ignored.
    let r = read(&set(&["a", "c"]), &pairs(&[("b", "c")]), &set(&["a", "c"]));
    assert!(r.holds.is_empty() && r.chains.is_empty());
    assert_eq!(r.ready, ids(&["a", "c"]));
}

#[test]
fn a_cycle_in_the_open_part_does_not_hang_or_panic() {
    let r = read(
        &set(&["a", "b"]),
        &pairs(&[("a", "b"), ("b", "a")]),
        &BTreeSet::new(),
    );
    assert!(r.critical.is_empty());
}

#[test]
fn two_hundred_items_lay_out_inside_the_budget() {
    let nodes: Vec<ItemId> = (0..200).map(|i| id(&format!("n{i:03}"))).collect();
    let mut edges = Vec::new();
    for i in 1..200usize {
        for k in [1, 3, 7, 11, 17] {
            if i >= k && edges.len() < 1000 {
                edges.push((nodes[i - k].clone(), nodes[i].clone()));
            }
        }
    }
    let start = std::time::Instant::now();
    let l = layout(&nodes, &edges);
    assert_eq!(l.cells.len(), 200);
    // Debug builds are far slower than the wasm release the budget names.
    assert!(start.elapsed().as_millis() < 1500, "{:?}", start.elapsed());
}
