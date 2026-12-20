use super::*;

const FIXTURE: &str = include_str!("../../../fixtures/architecture.json");

fn kbl_tree() -> String {
    let all: serde_json::Value = serde_json::from_str(FIXTURE).unwrap();
    parse_tree(&all["GetFelix/KBL"]).tree.unwrap()
}

#[test]
fn the_address_keeps_the_maps_place_and_other_views_drop_it() {
    let v = ArchView {
        repo: Some("GetFelix/KBL".into()),
        at: Some("core/work-fold".into()),
        part: Some("core/work-fold/State".into()),
        mode: MapMode::List,
        item: Some("42".into()),
        target: TargetMode::Target,
        heat: Some(heat::Measure::Followups),
        window: 90,
    };
    let search = encode_arch("view=arch&q=x", &v);
    assert_eq!(decode_arch(&search), v);
    assert!(search.contains("q=x"));
    // Only the architecture view reads them.
    assert_eq!(
        decode_arch(&search.replace("view=arch", "view=map")),
        ArchView::default()
    );
    assert_eq!(without_arch(&search), "view=arch&q=x");
    // The top of the default repo is the bare view.
    assert_eq!(encode_arch("view=arch", &ArchView::default()), "view=arch");
    // The default window stays out of the address, and one the map does not offer reads as it.
    assert!(
        !encode_arch(
            "view=arch",
            &ArchView {
                heat: Some(heat::Measure::Revert),
                window: 30,
                ..ArchView::default()
            }
        )
        .contains("awin")
    );
    assert_eq!(
        decode_arch("view=arch&awin=7&aheat=nope"),
        ArchView::default()
    );
}

#[test]
fn the_top_of_kbls_own_files_is_its_containers_with_the_app_left_of_the_core() {
    let top = level_of(&kbl_tree(), None).unwrap();
    assert_eq!(top.at.name, "KBL");
    assert!(top.trail.is_empty());
    assert!(top.parts.iter().all(|p| p.side == Side::In));
    let d = layout(&top);
    let x = |id: &str| d.boxes.iter().find(|(p, _)| p.id == id).unwrap().1.x;
    assert!(x("app") < x("tracker") && x("tracker") < x("core"));
    // Every box sits inside the frame, and every link is drawn.
    for (_, r) in &d.boxes {
        assert!(r.x >= d.frame.x && r.x + r.w <= d.frame.x + d.frame.w);
        assert!(r.y >= d.frame.y && r.y + r.h <= d.frame.y + d.frame.h);
    }
    assert_eq!(d.links.len(), top.links.len());
    assert!(d.width >= d.frame.x + d.frame.w && d.height >= d.frame.y + d.frame.h);
    assert!(
        summary(&top).starts_with("KBL holds 9 containers"),
        "{}",
        summary(&top)
    );
}

#[test]
fn a_component_shows_what_uses_it_on_the_left_and_what_it_uses_on_the_right() {
    let lvl = level_of(&kbl_tree(), Some("core/work-fold")).unwrap();
    assert_eq!(
        lvl.trail
            .iter()
            .map(|c| c.name.as_str())
            .collect::<Vec<_>>(),
        ["KBL", "kbl-core"]
    );
    let d = layout(&lvl);
    let at = |side: Side| {
        d.boxes
            .iter()
            .filter(|(p, _)| p.side == side)
            .map(|(_, r)| r.x)
            .collect::<Vec<_>>()
    };
    let (users, used) = (at(Side::Users), at(Side::Used));
    assert!(!used.is_empty(), "work-fold uses core/graph");
    assert!(users.iter().all(|x| *x + W <= d.frame.x));
    assert!(used.iter().all(|x| *x >= d.frame.x + d.frame.w));
    let graph = lvl.parts.iter().find(|p| p.id == "core/graph").unwrap();
    assert!(part_text(&lvl, graph).contains("used by it"));
    let (parts, links) = near(&lvl, "core/graph");
    assert!(!parts.is_empty() && parts.len() == links.len());
}

#[test]
fn a_method_has_no_parts_but_keeps_its_signature_and_links() {
    let tree = kbl_tree();
    let lvl = level_of(&tree, Some("core/work-fold/State/work_map")).unwrap();
    assert!(lvl.parts.iter().all(|p| p.side != Side::In));
    assert!(lvl.signature.is_some());
    assert!(summary(&lvl).contains("has no parts"));
    let d = layout(&lvl);
    assert!(d.frame.w >= 320.0);
    assert_eq!(
        level_of(&tree, Some("nope")).unwrap_err(),
        "Nothing in the architecture files has that id now."
    );
    assert_eq!(
        level_of("{", None).unwrap_err(),
        "The tree could not be read."
    );
}

#[test]
fn parts_read_as_their_kind_and_what_they_hold() {
    let lvl = level_of(&kbl_tree(), Some("core")).unwrap();
    let fold = lvl.parts.iter().find(|p| p.id == "core/work-fold").unwrap();
    let (l1, l2) = part_lines(fold);
    assert_eq!(l1, fold.name);
    assert!(l2.starts_with("Component \u{b7} "), "{l2}");
    assert_eq!(kind_label("interface"), "Interface");
    assert_eq!(parts_word("container"), "Components");
    let link = lvl.links.iter().find(|l| l.from == "tracker").unwrap();
    assert!(link_text(&lvl, link).starts_with("kbl-tracker uses kbl-core"));
}

#[test]
fn the_trackers_answers_read_as_repos_and_a_tree() {
    let repos = parse_repos(&serde_json::json!({
        "repos": [{ "repo": "GetFelix/KBL", "commit": "abc", "problems": 2 }, { "nope": 1 }]
    }));
    assert_eq!(repos.len(), 1);
    assert_eq!(repos[0].problems, 2);
    let t = parse_tree(&serde_json::json!({
        "repo": "GetFelix/KBL", "commit": "abc", "tree": null,
        "problems": [{ "file": "architecture/core.yaml", "element": "core/x", "message": "core/x.rs is not in the repo" }]
    }));
    assert!(t.tree.is_none());
    assert_eq!(
        t.problems[0].line(),
        "architecture/core.yaml, core/x: core/x.rs is not in the repo"
    );
}

#[test]
fn a_box_links_to_its_code_on_github_at_the_commit_read() {
    let c = "ec12fcb5e1109641dee37beb69ffd142f78bdef0";
    let t = parse_tree(&serde_json::json!({
        "repo": "GetFelix/KBL", "source": "github", "commit": c, "tree": null
    }));
    assert_eq!(
        code_href(&t, "core/src/work_fold.rs").as_deref(),
        Some(format!("https://github.com/GetFelix/KBL/blob/{c}/core/src/work_fold.rs").as_str())
    );
    assert_eq!(
        code_href(&t, "core/").as_deref(),
        Some(format!("https://github.com/GetFelix/KBL/tree/{c}/core").as_str())
    );
    // Odd names are encoded; a path out of the repo, the whole repo and
    // another source get no link.
    assert!(
        code_href(&t, "docs/a b.md")
            .unwrap()
            .ends_with("/docs/a%20b.md")
    );
    for bad in ["../x", "/etc/passwd", "a//b", "./", ""] {
        assert_eq!(code_href(&t, bad), None, "{bad}");
    }
    let gitlab = ArchTree {
        source: Some("gitlab".into()),
        ..t.clone()
    };
    assert_eq!(code_href(&gitlab, "core/"), None);
    let unread = ArchTree { commit: None, ..t };
    assert_eq!(code_href(&unread, "core/"), None);
}

#[test]
fn a_methods_frame_widens_for_its_signature_and_cuts_a_long_one() {
    let lvl = level_of(&kbl_tree(), Some("core/work-fold/State/work_map")).unwrap();
    let d = layout(&lvl);
    let sig = d.signature.clone().unwrap();
    assert_eq!(&sig, lvl.signature.as_ref().unwrap());
    assert!(d.frame.w >= sig.chars().count() as f64 * 7.4);
    let mut long = lvl.clone();
    long.signature = Some("x".repeat(400));
    let d = layout(&long);
    assert!(d.frame.w <= 720.0);
    assert!(d.signature.unwrap().ends_with('\u{2026}'));
    // A level with parts draws them, not its signature.
    let top = level_of(&kbl_tree(), Some("core")).unwrap();
    assert!(layout(&top).signature.is_none());
}

const PLACES: &str = r#"{
  "placed": [
    {"item": "7", "title": "Lay out the map", "stage": "ready",
     "spots": [{"element": "core/graph", "by": "files", "from": ["core/src/graph.rs"]}]},
    {"item": "9", "title": "Place work", "stage": "in_progress",
     "spots": [
       {"element": "app/ui", "by": "files", "from": ["app/src/ui/arch.rs"]},
       {"element": "core/work-fold/State/work_map", "by": "code", "from": ["State::work_map"]}
     ]}
  ],
  "unplaced": [{"item": "11", "title": "Docs", "why": "outside", "from": ["docs/x.md"]}],
  "omitted": 0
}"#;

#[test]
fn open_work_is_counted_in_every_box_that_holds_its_places() {
    let places = parse_places(PLACES).unwrap();
    let ids = |list: Vec<&Placed>| list.into_iter().map(|p| p.item.clone()).collect::<Vec<_>>();
    assert_eq!(ids(work_in(&places, "")), ["7", "9"]);
    assert_eq!(ids(work_in(&places, "core")), ["7", "9"]);
    assert_eq!(ids(work_in(&places, "core/work-fold")), ["9"]);
    assert_eq!(ids(work_in(&places, "app")), ["9"]);
    // A name that only starts the same is another element.
    assert_eq!(ids(work_in(&places, "core/work")), Vec::<String>::new());
    assert!(work_in(&places, "tracker").is_empty());

    let top = level_of(&kbl_tree(), None).unwrap();
    let mut holding = parts_holding(&top, &places, "9");
    holding.sort();
    assert_eq!(holding, ["app", "core"]);
    assert!(parts_holding(&top, &places, "unknown").is_empty());

    assert_eq!(
        spot_reason(&places.placed[1].spots[1]),
        "linked to State::work_map"
    );
    assert_eq!(
        spot_reason(&places.placed[0].spots[0]),
        "files name core/src/graph.rs"
    );
    assert_eq!(
        unplaced_reason(&places.unplaced[0]),
        "Nothing in the files holds docs/x.md."
    );
    assert_eq!(work_badge(0), None);
    assert_eq!(work_badge(3).as_deref(), Some("3"));
    assert_eq!(work_badge(120).as_deref(), Some("99+"));
    assert!(parse_places(r#"{"error": "bad_tree"}"#).is_err());
}

#[test]
fn a_link_that_would_cross_boxes_runs_along_the_gap_between_rows() {
    let lvl = level_of(&kbl_tree(), Some("ingest")).unwrap();
    let d = layout(&lvl);
    let inner: Vec<&Rect> = d
        .boxes
        .iter()
        .filter(|(p, _)| p.id.starts_with("ingest/"))
        .map(|(_, r)| r)
        .collect();
    let mut routed = 0;
    for l in &d.links {
        // A routed link has one straight run: `… {ax} {y}L{bx} {y}C…`.
        let Some((head, tail)) = l.path.split_once('L').filter(|_| l.path.contains('C')) else {
            continue;
        };
        routed += 1;
        let num = |s: &str| s.parse::<f64>().unwrap();
        let mut start = head.rsplit('C').next().unwrap().split(' ').rev();
        let y = num(start.next().unwrap());
        let ax = num(start.next().unwrap());
        let bx = num(tail.split(['C', ' ']).next().unwrap());
        let (lo, hi) = (ax.min(bx), ax.max(bx));
        for r in &inner {
            let crosses = r.x < hi && r.x + r.w > lo && r.y < y && r.y + r.h > y;
            assert!(!crosses, "{} → {} runs through a box", l.from, l.to);
        }
    }
    assert!(routed > 0, "ingest has links that need routing");
}

#[test]
fn the_station_reads_its_pass_and_says_when_the_next_sweep_can_open() {
    let day = 86_400_000u64;
    let read = serde_json::json!({
        "repo": "GetFelix/KBL",
        "source": "github",
        "tree": null,
        "problems": [],
        "station": {
            "source": "github",
            "every_days": 7,
            "off": false,
            "open": null,
            "last": { "item": "wA", "title": "Draft the architecture files for GetFelix/KBL", "reason": "missing", "closed": true },
            "last_commit": "ab12",
            "next_sweep_ms": 10 * day
        }
    });
    let t = parse_tree(&read);
    let s = t.station.clone().unwrap();
    assert_eq!(s.every_days, Some(7));
    assert!(s.open.is_none());
    assert_eq!(s.last.as_ref().unwrap().item.as_deref(), Some("wA"));
    assert!(s.last.as_ref().unwrap().closed);
    let now = (3 * day) as f64;
    assert_eq!(
        station_line(Some(&s), true, now),
        "Swept every 7 days when the code moves. The next sweep can open in 7 days."
    );
    assert_eq!(
        station_line(Some(&s), true, (10 * day - 2 * 3_600_000) as f64),
        "Swept every 7 days when the code moves. The next sweep can open in 2 h."
    );
    assert_eq!(
        station_line(Some(&s), true, (11 * day) as f64),
        "Swept every 7 days when the code moves. The next sweep opens on the next push."
    );
    assert!(can_ask(&t, true, false));
    // Signed out, or on the built-in log, there is nothing to ask.
    assert!(!can_ask(&t, false, false));
    assert!(!can_ask(&t, true, true));
    let r = review_request(&t).unwrap();
    assert_eq!(r.path, "/v1/work/architecture");
    assert_eq!(
        r.body,
        serde_json::json!({ "source": "github", "repo": "GetFelix/KBL" })
    );

    // An open pass is named, and a second ask waits for it.
    let open = Station {
        open: Some(StationPass {
            item: Some("wB".into()),
            title: "Review".into(),
            reason: Some("asked".into()),
            closed: false,
        }),
        ..s.clone()
    };
    assert_eq!(
        station_line(Some(&open), true, now),
        "A pass is open, reviewing the files:"
    );
    let drifted = Station {
        open: Some(StationPass {
            reason: Some("drift".into()),
            ..open.open.clone().unwrap()
        }),
        ..s.clone()
    };
    assert_eq!(
        station_line(Some(&drifted), true, now),
        "A pass is open, catching the files up with new calls and files:"
    );
    let busy = ArchTree {
        station: Some(open),
        ..t.clone()
    };
    assert!(!can_ask(&busy, true, false));

    // Off, and before the station has opened anything.
    let off = Station { off: true, ..s };
    assert!(station_line(Some(&off), true, now).starts_with("The station is off"));
    assert!(station_line(None, false, now).contains("first draft"));

    // A repo the tracker read from no known source can't be asked about.
    let unread = ArchTree {
        source: None,
        station: None,
        ..t
    };
    assert!(!can_ask(&unread, true, false));
    assert!(review_request(&unread).is_none());
}

#[test]
fn a_refused_ask_reads_plainly() {
    assert_eq!(
        review_refusal(Some("duplicate"), "x"),
        "A pass on these files is already open."
    );
    assert!(review_refusal(Some("limit_reached"), "x").starts_with("Too many"));
    assert_eq!(review_refusal(Some("forbidden"), "No role"), "No role");
    assert_eq!(review_refusal(None, "Offline"), "Offline");
}

#[test]
fn a_station_read_with_gaps_is_not_filled_in() {
    let tree = |station: serde_json::Value| {
        parse_tree(&serde_json::json!({ "repo": "o/r", "source": "github", "station": station }))
    };
    // No interval, or zero, is unknown, not a week.
    for read in [
        serde_json::json!({ "off": false }),
        serde_json::json!({ "every_days": 0 }),
        serde_json::json!({ "every_days": "7" }),
    ] {
        let s = tree(read).station.unwrap();
        assert_eq!(s.every_days, None);
        assert_eq!(
            station_line(Some(&s), true, 0.0),
            "Swept when the code moves. The next sweep opens on the next push."
        );
    }
    let one = tree(serde_json::json!({ "every_days": 1 }))
        .station
        .unwrap();
    assert!(station_line(Some(&one), true, 0.0).starts_with("Swept every day when"));

    // A pass the read names without an item is still open.
    let t = tree(
        serde_json::json!({ "every_days": 7, "open": { "title": "Review", "reason": "asked" } }),
    );
    let open = t.station.as_ref().unwrap().open.as_ref().unwrap();
    assert_eq!(open.item, None);
    assert!(pass_open(&t));
    assert!(!can_ask(&t, true, false));
    assert_eq!(
        station_line(t.station.as_ref(), true, 0.0),
        "A pass is open, reviewing the files:"
    );

    // No station, null, or something that is not an object: none, and the ask is open.
    for read in [
        serde_json::Value::Null,
        serde_json::json!("on"),
        serde_json::json!(3),
        serde_json::json!([1]),
    ] {
        let t = tree(read);
        assert!(t.station.is_none());
        assert!(can_ask(&t, true, false));
    }
    let absent = parse_tree(&serde_json::json!({ "repo": "o/r", "source": "github" }));
    assert!(absent.station.is_none());
    // An open that is not an object is no pass.
    assert!(!pass_open(&tree(serde_json::json!({ "open": "x" }))));
}

#[test]
fn an_ask_with_no_stated_reason_is_read_again() {
    assert!(ask_may_have_landed(&serde_json::Value::Null));
    assert!(!ask_may_have_landed(
        &serde_json::json!({ "why": "duplicate" })
    ));
    assert_eq!(REREAD_WAITS_MS.iter().sum::<u32>(), 6_000);
}

/// The first and last points of a drawn path.
fn ends(path: &str) -> ((f64, f64), (f64, f64)) {
    let nums: Vec<f64> = path
        .split(|c: char| c.is_ascii_alphabetic() || c == ' ')
        .filter(|s| !s.is_empty())
        .map(|s| s.parse().unwrap())
        .collect();
    let n = nums.len();
    ((nums[0], nums[1]), (nums[n - 2], nums[n - 1]))
}

/// Whether a point sits on a rectangle's outline, give or take half a pixel.
fn on_edge(p: (f64, f64), r: &Rect) -> bool {
    let e = 0.6;
    let within_x = p.0 >= r.x - e && p.0 <= r.x + r.w + e;
    let within_y = p.1 >= r.y - e && p.1 <= r.y + r.h + e;
    let on_side = (p.0 - r.x).abs() < e || (p.0 - (r.x + r.w)).abs() < e;
    let on_top = (p.1 - r.y).abs() < e || (p.1 - (r.y + r.h)).abs() < e;
    within_x && within_y && (on_side || on_top)
}

#[test]
fn every_drawn_link_starts_and_ends_on_a_box_it_names_at_every_level() {
    let tree = kbl_tree();
    let all: serde_json::Value = serde_json::from_str(&tree).unwrap();
    let mut ats: Vec<Option<String>> = vec![None];
    for e in all["elements"].as_array().unwrap() {
        ats.push(Some(e["id"].as_str().unwrap().to_string()));
    }
    let mut drawn = 0;
    for at in ats {
        let Ok(level) = level_of(&tree, at.as_deref()) else {
            continue;
        };
        // The whole level, as Show all links draws it, and each box's own links, as a selection
        // or a pointer draws them.
        let mut shown = vec![(level.clone(), None)];
        for p in &level.parts {
            shown.push((links_of(&level, Some(&p.id)), Some(p.id.clone())));
        }
        for (lv, one) in shown {
            let d = layout_around(&lv, one.as_deref());
            let rect = |id: &str| {
                if id == level.at.id {
                    Some(d.frame)
                } else {
                    d.boxes.iter().find(|(p, _)| p.id == id).map(|(_, r)| *r)
                }
            };
            for l in &d.links {
                let (a, b) = ends(&l.path);
                let (ra, rb) = (rect(&l.from).unwrap(), rect(&l.to).unwrap());
                let count = lv
                    .links
                    .iter()
                    .find(|x| x.from == l.from && x.to == l.to)
                    .unwrap()
                    .count;
                assert_eq!(l.count, count);
                assert!(
                    on_edge(a, &ra),
                    "{at:?}: {} -> {} starts off {}: {a:?} {ra:?}",
                    l.from,
                    l.to,
                    l.from
                );
                assert!(
                    on_edge(b, &rb),
                    "{at:?}: {} -> {} ends off {}: {b:?} {rb:?}",
                    l.from,
                    l.to,
                    l.to
                );
                drawn += 1;
            }
            // With one box's links drawn, lines into it fan in to one arrowhead, and lines into
            // any other box meet it apart, so no two arrowheads half cover each other. Show all
            // links can crowd a busy box's edge.
            for (i, x) in d.links.iter().enumerate().filter(|_| one.is_some()) {
                for y in &d.links[i + 1..] {
                    if x.to == y.to {
                        let (a, b) = (ends(&x.path).1, ends(&y.path).1);
                        let apart = (a.0 - b.0).abs() + (a.1 - b.1).abs();
                        let same_edge = (a.0 - b.0).abs() < 0.1 || (a.1 - b.1).abs() < 0.1;
                        assert!(
                            !(0.1..8.0).contains(&apart) || !same_edge,
                            "{at:?}: {} and {} meet {} at one point: {} / {}",
                            x.from,
                            y.from,
                            x.to,
                            x.path,
                            y.path
                        );
                    }
                }
            }
        }
    }
    assert!(drawn > 50, "{drawn}");
}

#[test]
fn a_box_shows_only_its_own_links_and_nothing_shows_none() {
    let level = level_of(&kbl_tree(), None).unwrap();
    assert!(layout(&links_of(&level, None)).links.is_empty());
    let mcp = layout(&links_of(&level, Some("mcp")));
    assert!(!mcp.links.is_empty());
    assert!(mcp.links.iter().all(|l| l.from == "mcp" || l.to == "mcp"));
    // Two links from kbl-mcp to kbl-metrics are one line that says so.
    let metrics = mcp.links.iter().find(|l| l.to == "metrics").unwrap();
    assert_eq!(metrics.count, 2);
}

#[test]
fn a_slice_says_what_was_cut_and_why_an_item_sits_nowhere() {
    let s = parse_slice(
        r#"{"spots":[{"element":"core","by":"files","from":["core/"]}],
            "elements":[{"id":"core","kind":"container","name":"Core","role":"spot",
                         "uses":[{"other":"wasm"}]},
                        {"id":"wasm","kind":"container","name":"Wasm","role":"neighbour"}],
            "cut":{"elements":12,"links":1}}"#,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        s.cut_text().as_deref(),
        Some("12 more parts and 1 link not sent")
    );
    assert_eq!(s.name_of("wasm"), "Wasm");
    assert_eq!(s.name_of("gone"), "gone");
    assert_eq!(s.in_role("spot").count(), 1);
    assert!(s.unplaced_text().is_none());
    let one = AgentSlice {
        cut: SliceCut {
            elements: 1,
            links: 0,
        },
        ..AgentSlice::default()
    };
    assert_eq!(one.cut_text().as_deref(), Some("1 more part not sent"));
    assert!(AgentSlice::default().cut_text().is_none());
    let outside = parse_slice(
        r#"{"spots":[],"elements":[],"unplaced":{"why":"outside","from":["docs/a.md"]},"cut":{"elements":0,"links":0}}"#,
    )
    .unwrap()
    .unwrap();
    assert_eq!(
        outside.unplaced_text().as_deref(),
        Some("The agent was told its work sits on no part: nothing on the map holds docs/a.md.")
    );
    assert_eq!(parse_slice("null"), Ok(None));
    assert!(parse_slice(r#"{"error":"bad_tree"}"#).is_err());
    // The pulse is a class the stylesheet turns into an outline under reduced motion.
    assert_eq!(spot_class(true), "slice-box slice-spot held");
    assert_eq!(spot_class(false), "slice-box slice-spot");
}

/// A tree with a planned container, a retiring one, a planned link and a use a rule forbids.
fn target_tree() -> String {
    serde_json::json!({
        "elements": [
            {"id": "", "kind": "system", "name": "Shop", "children": ["core", "api", "queue", "old"]},
            {"id": "core", "kind": "container", "name": "core", "parent": "", "path": "core/", "children": ["core/fold"]},
            {"id": "core/fold", "kind": "component", "name": "Fold", "parent": "core", "path": "core/fold.rs"},
            {"id": "api", "kind": "container", "name": "api", "parent": "", "path": "api/"},
            {"id": "queue", "kind": "container", "name": "Queue", "parent": "", "state": "planned"},
            {"id": "old", "kind": "container", "name": "Old jobs", "parent": "", "path": "old/", "state": "retiring"}
        ],
        "relations": [
            {"from": "api", "to": "core"},
            {"from": "api", "to": "queue", "planned": true},
            {"from": "core/fold", "to": "api"},
            {"from": "old", "to": "core"}
        ],
        "rules": [
            {"deny": ["core"], "uses": ["api"], "about": "core never depends on a service.", "file": "shop.yaml"}
        ]
    })
    .to_string()
}

#[test]
fn a_level_reads_states_planned_links_and_broken_rules() {
    let top = level_of(&target_tree(), None).unwrap();
    let part = |id: &str| top.parts.iter().find(|p| p.id == id).unwrap().clone();
    assert_eq!(part("queue").state, Some(PartState::Planned));
    assert_eq!(part("old").state, Some(PartState::Retiring));
    assert_eq!(part("core").violations, 1);
    assert_eq!(part("core").rules, [0]);
    assert_eq!(state_tag(&part("queue")), Some("Planned"));
    assert!(part_text(&top, &part("old")).starts_with("Retiring: Old jobs"));
    assert!(part_text(&top, &part("core")).ends_with("breaks 1 rule"));
    let link = |from: &str, to: &str| {
        top.links
            .iter()
            .find(|l| l.from == from && l.to == to)
            .unwrap()
            .clone()
    };
    assert!(link("api", "queue").planned);
    assert_eq!(
        breaks_text(&top, &link("core", "api")).as_deref(),
        Some("Breaks rule: core never depends on a service.")
    );
    assert_eq!(breaks_text(&top, &link("api", "core")), None);
    assert_eq!(
        target_line(&top).as_deref(),
        Some("1 planned \u{b7} 1 retiring \u{b7} 1 link breaks a rule")
    );
}

#[test]
fn actual_leaves_out_what_is_planned_and_target_fades_the_rest() {
    let top = level_of(&target_tree(), None).unwrap();
    let actual = for_target(&top, TargetMode::Actual);
    assert!(actual.parts.iter().all(|p| p.id != "queue"));
    assert!(actual.links.iter().all(|l| l.to != "queue"));
    assert_eq!(for_target(&top, TargetMode::Both), top);
    assert_eq!(for_target(&top, TargetMode::Target), top);
    let faded: Vec<&str> = top
        .parts
        .iter()
        .filter(|p| faded_in_target(p))
        .map(|p| p.id.as_str())
        .collect();
    assert_eq!(faded, ["core", "api"]);
    // Kept in the address, and Both by default.
    let v = ArchView {
        target: TargetMode::Actual,
        ..ArchView::default()
    };
    let search = encode_arch("view=arch", &v);
    assert!(search.contains("atarget=actual"));
    assert_eq!(decode_arch(&search).target, TargetMode::Actual);
    assert!(!encode_arch("view=arch", &ArchView::default()).contains("atarget"));
    assert_eq!(
        rule_text(&LevelRule {
            deny: vec!["core".into()],
            uses: vec!["api".into(), "web".into()],
            about: None,
            here: false,
        }),
        "core must not use api, web"
    );
}

#[test]
fn drift_reads_as_links_and_files_to_add_with_its_trend_and_badges() {
    let commit = "abc1234def5678abc1234def5678abc1234def56";
    let v = serde_json::json!({
        "repo": "GetFelix/KBL",
        "drift": {
            "commit": commit,
            "calls": 2400,
            "between": 310,
            "totals": { "unlinked": 3, "unlinked_calls": 14, "undescribed": 1, "unbacked": 2 },
            "parts": [
                { "part": "core", "unlinked": 3, "unlinked_calls": 14, "undescribed": 0, "unbacked": 0 },
                { "part": "tool", "unlinked": 0, "unlinked_calls": 0, "undescribed": 1, "unbacked": 0 },
                { "part": "app", "unlinked": 0, "unlinked_calls": 0, "undescribed": 0, "unbacked": 2 }
            ],
            "points": [
                { "commit": "a", "at_ms": 1, "totals": { "unlinked": 1, "undescribed": 1 } },
                { "commit": "b", "at_ms": 2, "totals": { "unlinked": 0, "undescribed": 0 } },
                { "commit": commit, "at_ms": 3, "totals": { "unlinked": 3, "undescribed": 1 } }
            ],
            "swept": 2
        }
    });
    let t = parse_tree(&v);
    let d = t.drift.clone().unwrap();
    assert_eq!(d.gate(), 4);
    assert_eq!(d.points, [2, 0, 4]);
    assert_eq!(
        drift_line(&d),
        "Drift at abc1234: 3 links and 1 file to add."
    );
    assert_eq!(
        drift_trend(&d).as_deref(),
        Some("Up 2 since the last pass.")
    );
    // Before any pass has closed, the trend runs over the counts kept.
    let unswept = Drift {
        swept: None,
        ..d.clone()
    };
    assert_eq!(
        drift_trend(&unswept).as_deref(),
        Some("Up 2 over the last 3 counts.")
    );
    let one = Drift {
        swept: None,
        points: vec![4],
        ..d.clone()
    };
    assert_eq!(drift_trend(&one), None);
    let fell = Drift {
        swept: Some(6),
        ..d.clone()
    };
    assert_eq!(
        drift_trend(&fell).as_deref(),
        Some("Down 2 since the last pass.")
    );
    // A part with only unbacked uses gets no badge: the gate does not count them.
    assert_eq!(drift_badge(Some(&d), "core"), Some(3));
    assert_eq!(drift_badge(Some(&d), "tool"), Some(1));
    assert_eq!(drift_badge(Some(&d), "app"), None);
    assert_eq!(drift_badge(None, "core"), None);
    assert_eq!(
        drift_badge_text(1),
        "1 link or file for the architecture files to add"
    );
    assert_eq!(
        sparkline(&d.points, 80.0, 16.0),
        "0.0,8.0 40.0,16.0 80.0,0.0"
    );
    assert_eq!(sparkline(&[4], 80.0, 16.0), "");
    let clean = Drift {
        unlinked: 0,
        undescribed: 0,
        ..d
    };
    assert_eq!(
        drift_line(&clean),
        "No drift at abc1234: every call between parts has a link and every file a part."
    );
    // No drift block: none.
    assert_eq!(parse_tree(&serde_json::json!({ "repo": "x" })).drift, None);
}

#[test]
fn with_heat_on_the_parts_inside_rank_hottest_first_and_only_hot_ones_lead_the_detail() {
    use heat::{Heat, Hot, Measure, hottest_inside, ranked};
    let top = level_of(&kbl_tree(), None).unwrap();
    let ids: Vec<String> = top
        .parts
        .iter()
        .filter(|p| p.side == Side::In)
        .map(|p| p.id.clone())
        .collect();
    assert!(ids.len() >= 3, "{ids:?}");
    let h = |id: &str, merged: u32, reverted: u32| Heat {
        element: id.to_owned(),
        merged,
        reverted,
        ..Heat::default()
    };
    let hot = Hot {
        min_sample: 5,
        elements: vec![
            h(&ids[0], 10, 1),
            h(&ids[1], 10, 6),
            // Too few to say: after every part with a rate.
            h(&ids[2], 2, 2),
        ],
        ..Hot::default()
    };
    let order: Vec<&str> = ranked(&top, &hot, Measure::Revert)
        .iter()
        .map(|(p, _)| p.id.as_str())
        .collect();
    assert_eq!(&order[..3], [&ids[1], &ids[0], &ids[2]]);
    let first = &ranked(&top, &hot, Measure::Revert)[0].1;
    assert_eq!(first.text, "reverted 60% of 10");
    let lead: Vec<&str> = hottest_inside(&top, &hot, Measure::Revert)
        .iter()
        .map(|(p, _)| p.id.as_str())
        .collect();
    assert_eq!(lead, [&ids[1], &ids[0]]);
    assert!(hottest_inside(&top, &hot, Measure::Failed).is_empty());
}
