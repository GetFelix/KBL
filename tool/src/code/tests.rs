//! `code-index` and `code-edges` on the shared fixture in
//! `core/tests/callgraph`: the file `code-index` writes for a SCIP index, and
//! the record `code-edges` prints, which ingest's test checks it writes too.

use super::*;

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../core/tests/callgraph");
const COMMIT: &str = "5d2c0a7e9f1b3c4d5e6f708192a3b4c5d6e7f809";

fn fixture(name: &str) -> Vec<u8> {
    std::fs::read(format!("{FIXTURE}/{name}")).unwrap()
}

fn varint(mut v: u64, out: &mut Vec<u8>) {
    loop {
        let b = (v & 0x7f) as u8;
        v >>= 7;
        if v == 0 {
            out.push(b);
            return;
        }
        out.push(b | 0x80);
    }
}

fn bytes_field(field: u64, bytes: &[u8], out: &mut Vec<u8>) {
    varint(field << 3 | 2, out);
    varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

/// One occurrence: a range on `line`, a symbol, and whether it defines it.
fn occ(line: u64, symbol: &str, def: bool) -> Vec<u8> {
    let mut range = Vec::new();
    for v in [line, 4, 12] {
        varint(v, &mut range);
    }
    let mut out = Vec::new();
    bytes_field(1, &range, &mut out);
    bytes_field(2, symbol.as_bytes(), &mut out);
    if def {
        varint(3 << 3, &mut out);
        varint(1, &mut out);
    }
    out
}

fn doc(path: &str, occs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    bytes_field(1, path.as_bytes(), &mut out);
    for o in occs {
        bytes_field(2, o, &mut out);
    }
    out
}

const RETAIN: &str = "rust-analyzer cargo felix 0.4.0 orders/retain().";
const PURGE: &str = "rust-analyzer cargo felix 0.4.0 orders/purge().";
const SWEEP: &str = "rust-analyzer cargo felix 0.4.0 orders/sweep().";
const GET: &str = "rust-analyzer cargo felix 0.4.0 users/get().";
const ORDER: &str = "rust-analyzer cargo felix 0.4.0 orders/Order#";

/// orders.rs: `retain` (line 1); `purge` (line 10) calls `sweep`; `sweep`
/// (line 20) calls `retain` and names the `Order` type. users.rs: `get`
/// (line 1) calls `purge`.
pub(crate) fn sample_scip() -> Vec<u8> {
    let orders = doc(
        "src/orders.rs",
        &[
            occ(0, RETAIN, true),
            occ(5, ORDER, true),
            occ(9, PURGE, true),
            occ(11, SWEEP, false),
            occ(19, SWEEP, true),
            occ(21, RETAIN, false),
            occ(22, ORDER, false),
        ],
    );
    let users = doc("src/users.rs", &[occ(0, GET, true), occ(3, PURGE, false)]);
    let mut out = Vec::new();
    bytes_field(2, &orders, &mut out);
    bytes_field(2, &users, &mut out);
    out
}

#[test]
fn code_index_writes_the_fixture_file_for_the_sample_index() {
    let (bytes, skipped) = index_bytes(&sample_scip(), COMMIT).unwrap();
    assert_eq!(bytes, fixture("index.json"));
    assert_eq!((skipped.symbols, skipped.repeated), (0, 0));
    let g = callgraph::parse(&bytes, Some(COMMIT)).unwrap();
    assert_eq!((g.nodes.len(), g.edges.len()), (4, 3));
    assert!(index_bytes(&sample_scip(), "main").is_err());
    assert!(index_bytes(b"\x0b", COMMIT).is_err());
}

#[test]
fn code_edges_prints_the_fixture_record_and_writes_its_slice() {
    let out = edges(&fixture("index.json"), &fixture("links.json")).unwrap();
    let want: serde_json::Value = serde_json::from_slice(&fixture("record.json")).unwrap();
    assert_eq!(serde_json::to_value(&out.record).unwrap(), want);
    assert_eq!(
        want["slice"],
        kbl_core::artifact::ArtifactId::of(&out.slice_bytes).as_str()
    );
    // The slice is the fixture the dashboard's tests draw.
    assert_eq!(out.slice_bytes, fixture("slice.json"));
    // A forged file gives no record.
    let mut forged = fixture("index.json");
    forged.truncate(forged.len() - 2);
    assert!(edges(&forged, &fixture("links.json")).is_err());
    assert!(edges(&fixture("index.json"), b"{}").is_err());
}

#[test]
fn the_commands_read_their_files_and_refuse_one_over_the_limit() {
    let dir = std::env::temp_dir().join(format!("kbl-code-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let scip_path = dir.join("index.scip");
    std::fs::write(&scip_path, sample_scip()).unwrap();
    let out = dir.join("index.json");
    run_index(IndexArgs {
        scip: scip_path,
        commit: COMMIT.into(),
        out: Some(out.clone()),
    })
    .unwrap();
    assert_eq!(std::fs::read(&out).unwrap(), fixture("index.json"));
    let slice = dir.join("slice.json");
    run_edges(EdgesArgs {
        index: out,
        links: format!("{FIXTURE}/links.json").into(),
        slice: Some(slice.clone()),
    })
    .unwrap();
    assert!(callgraph::parse_slice(&std::fs::read(&slice).unwrap()).is_some());
    let big = dir.join("big");
    std::fs::write(&big, vec![b' '; 11]).unwrap();
    assert!(read_bounded(&big, 10).is_err());
    assert_eq!(read_bounded(&big, 11).unwrap().len(), 11);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn the_cli_names_both_commands() {
    use clap::Parser as _;
    let cli = crate::Cli::try_parse_from([
        "kbl-tool",
        "code-index",
        "--scip",
        "a.scip",
        "--commit",
        COMMIT,
    ])
    .unwrap();
    assert!(matches!(cli.command, crate::Command::CodeIndex(_)));
    let cli = crate::Cli::try_parse_from([
        "kbl-tool",
        "code-edges",
        "--index",
        "i.json",
        "--links",
        "l.json",
    ])
    .unwrap();
    assert!(matches!(cli.command, crate::Command::CodeEdges(_)));
}
