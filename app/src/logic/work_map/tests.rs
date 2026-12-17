use super::*;

fn map() -> WorkMap {
    parse_map(
        r#"{
        "lanes": [
            {"key": "feature:f1", "kind": "feature", "label": "Retention windows", "feature": "f1", "items": 3},
            {"key": "repo:GetFelix/felix", "kind": "repo", "label": "GetFelix/felix", "items": 2}
        ],
        "nodes": [
            {"id": "t1", "title": "Window record", "stage": "held", "holder": "worker-1", "lane": 0, "col": 0, "row": 0, "holds": 2},
            {"id": "t2", "title": "Window fold", "stage": "blocked", "lane": 0, "col": 1, "row": 0, "holds": 1},
            {"id": "t3", "title": "Window page", "stage": "blocked", "lane": 0, "col": 2, "row": 0},
            {"id": "r1", "title": "Log rotation", "stage": "needs_you", "needs": "question", "lane": 1, "col": 0, "row": 1},
            {"id": "r2", "title": "Index size", "stage": "ready", "lane": 1, "col": 3, "row": 2}
        ],
        "links": [
            {"kind": "waits", "from": "t1", "to": "t2", "held": true},
            {"kind": "waits", "from": "t2", "to": "t3", "held": true},
            {"kind": "shares", "from": "r1", "to": "t2", "files": ["core/src/log.rs"]},
            {"kind": "related", "from": "r1", "to": "r2"}
        ],
        "columns": 4, "rows": 3, "omitted": 0
    }"#,
    )
    .unwrap()
}

#[test]
fn the_address_keeps_the_maps_form_filters_and_selection() {
    let v = MapView {
        mode: MapMode::List,
        lane: Some("repo:GetFelix/felix".into()),
        focus: Focus::Blocked,
        hidden: [LinkKind::Related, LinkKind::Split].into(),
        node: Some("t2".into()),
    };
    let search = encode_map("view=map&project=github%3Agetfelix%2Fkbl", &v);
    assert_eq!(
        search,
        "view=map&project=github%3Agetfelix%2Fkbl&mview=list&mlane=repo%3AGetFelix%2Ffelix&mshow=blocked&mhide=split%2Crelated&mnode=t2"
    );
    assert_eq!(decode_map(&search), v);
    // Another view has no map.
    assert_eq!(decode_map("view=all&mshow=blocked"), MapView::default());
    assert_eq!(encode_map("view=map", &MapView::default()), "view=map");
}

#[test]
fn filters_keep_a_lane_or_what_needs_attention() {
    let m = map();
    let ids =
        |v: &MapView| -> Vec<String> { shown(&m, v, None).iter().map(|n| n.id.clone()).collect() };
    assert_eq!(ids(&MapView::default()).len(), 5);
    let lane = MapView {
        lane: Some("feature:f1".into()),
        ..MapView::default()
    };
    assert_eq!(ids(&lane), ["t1", "t2", "t3"]);
    let blocked = MapView {
        focus: Focus::Blocked,
        ..MapView::default()
    };
    assert_eq!(ids(&blocked), ["t2", "t3"]);
    let needs = MapView {
        focus: Focus::NeedsYou,
        ..MapView::default()
    };
    assert_eq!(ids(&needs), ["r1"]);
    let moving = MapView {
        focus: Focus::Moving,
        ..MapView::default()
    };
    assert_eq!(ids(&moving), ["t1"]);
    let scope: BTreeSet<String> = ["t1".to_string(), "r2".to_string()].into();
    let scoped: Vec<_> = shown(&m, &MapView::default(), Some(&scope))
        .iter()
        .map(|n| n.id.as_str())
        .collect();
    assert_eq!(scoped, ["t1", "r2"]);
}

#[test]
fn what_is_drawn_is_packed_again_with_empty_columns_and_rows_dropped() {
    let m = map();
    let keep = shown(&m, &MapView::default(), None);
    let d = drawn(&m, &keep, &BTreeSet::new(), &BTreeSet::new());
    assert_eq!(d.columns, 4);
    assert_eq!(d.bands.len(), 2);
    assert_eq!((d.bands[0].top, d.bands[0].rows), (0, 1));
    assert_eq!((d.bands[1].top, d.bands[1].rows), (1, 1));
    let at = |id: &str| {
        let c = d.cells.iter().find(|c| c.node.id == id).unwrap();
        (c.col, c.row, c.band)
    };
    assert_eq!(at("r1"), (0, 1, 1));
    assert_eq!(at("r2"), (3, 1, 1));
    assert_eq!(d.links.len(), 4);

    // Only the repo lane: one band at the top, and only its columns.
    let v = MapView {
        lane: Some("repo:GetFelix/felix".into()),
        ..MapView::default()
    };
    let keep = shown(&m, &v, None);
    let d = drawn(&m, &keep, &[LinkKind::Shares].into(), &BTreeSet::new());
    assert_eq!(d.columns, 2);
    assert_eq!(d.rows, 1);
    let r2 = d.cells.iter().find(|c| c.node.id == "r2").unwrap();
    assert_eq!((r2.col, r2.row, r2.band), (1, 0, 0));
    // The shared-file link leaves with t2; the relation stays.
    assert_eq!(d.links.len(), 1);
    assert_eq!(d.links[0].kind, LinkKind::Related);
}

#[test]
fn selecting_an_item_lights_its_chain_and_direct_neighbours() {
    let m = map();
    let near = around(&m, "t2");
    assert_eq!(
        near.iter().map(String::as_str).collect::<Vec<_>>(),
        ["r1", "t1", "t2", "t3"]
    );
    let r2 = m.nodes.iter().find(|n| n.id == "r2").unwrap();
    let v = MapView {
        node: Some("t2".into()),
        ..MapView::default()
    };
    assert!(cell_classes(r2, &v, &near).contains("dim"));
    let t2 = m.nodes.iter().find(|n| n.id == "t2").unwrap();
    assert_eq!(
        cell_classes(t2, &v, &near),
        "gnode s-blocked holder selected in-chain"
    );
    assert_eq!(
        link_classes(&m.links[0], &near),
        "edge k-waits held in-chain"
    );
    assert_eq!(link_classes(&m.links[3], &near), "edge k-related dim");
}

#[test]
fn words_say_what_each_link_and_item_means() {
    let m = map();
    assert_eq!(link_text(&m.links[0]), "t2 waits for t1");
    assert_eq!(
        link_text(&m.links[2]),
        "r1 and t2 both change core/src/log.rs; r1 goes first"
    );
    let t2 = m.nodes.iter().find(|n| n.id == "t2").unwrap();
    assert_eq!(
        node_text(&m, t2),
        "t2, Window fold: Blocked, in Retention windows, waits for t1, holds back 1 item, shares files with r1"
    );
    assert_eq!(
        row_links(&m, t2),
        "waits for t1 · holds back 1 item · shares core/src/log.rs with r1"
    );
    let keep = shown(&m, &MapView::default(), None);
    assert_eq!(
        summary(&m, &keep),
        "5 open items in 2 lanes, 1 need you, 2 blocked, 1 in progress, 1 ready."
    );
}

#[test]
fn the_list_groups_by_what_each_item_needs() {
    let m = map();
    let keep = shown(&m, &MapView::default(), None);
    let groups: Vec<(&str, Vec<&str>)> = list_groups(&keep)
        .into_iter()
        .map(|(g, rows)| (g.label(), rows.iter().map(|n| n.id.as_str()).collect()))
        .collect();
    assert_eq!(
        groups,
        [
            ("Needs you", vec!["r1"]),
            ("Blocked", vec!["t2", "t3"]),
            ("In progress", vec!["t1"]),
            ("Ready to start", vec!["r2"]),
        ]
    );
}

#[test]
fn items_with_no_link_fold_into_one_box_until_their_lane_is_opened() {
    let mut m = map();
    for i in 0..3 {
        m.nodes.push(MapNode {
            id: format!("q{i}"),
            title: format!("Loose {i}"),
            stage: Some("ready".into()),
            lane: 1,
            col: 0,
            row: 3 + i,
            ..MapNode::default()
        });
    }
    let keep = shown(&m, &MapView::default(), None);
    let d = drawn(&m, &keep, &BTreeSet::new(), &BTreeSet::new());
    let fold: Vec<_> = d.cells.iter().filter(|c| c.folded > 0).collect();
    assert_eq!(fold.len(), 1);
    assert_eq!(fold[0].node.id, "repo:GetFelix/felix");
    assert_eq!(fold[0].node.title, "3 items with no link");
    assert_eq!((fold[0].col, fold[0].row), (0, 2));
    assert_eq!(d.bands[1].shown, 5);
    assert!(d.cells.iter().all(|c| !c.node.id.starts_with('q')));

    let opened: BTreeSet<String> = ["repo:GetFelix/felix".to_string()].into();
    let d = drawn(&m, &keep, &BTreeSet::new(), &opened);
    assert!(d.cells.iter().all(|c| c.folded == 0));
    assert_eq!(
        d.cells
            .iter()
            .filter(|c| c.node.id.starts_with('q'))
            .count(),
        3
    );
}
