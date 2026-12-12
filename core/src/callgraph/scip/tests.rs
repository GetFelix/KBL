//! The SCIP reader against a small hand-made encoder: the graph rule on a
//! known index, and refusals (never a panic) for forged, truncated, mutated
//! and oversized input.

use super::*;

const C1: &str = "1111111111111111111111111111111111111111";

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

fn tag(field: u64, wire: u8, out: &mut Vec<u8>) {
    varint(field << 3 | u64::from(wire), out);
}

fn field_bytes(field: u64, bytes: &[u8], out: &mut Vec<u8>) {
    tag(field, 2, out);
    varint(bytes.len() as u64, out);
    out.extend_from_slice(bytes);
}

fn packed(field: u64, values: &[i32], out: &mut Vec<u8>) {
    let mut inner = Vec::new();
    for v in values {
        varint(*v as i64 as u64, &mut inner);
    }
    field_bytes(field, &inner, out);
}

struct Occ<'a> {
    range: Vec<i32>,
    symbol: &'a str,
    def: bool,
    enclosing: Option<Vec<i32>>,
}

fn occ(o: &Occ<'_>) -> Vec<u8> {
    let mut out = Vec::new();
    packed(1, &o.range, &mut out);
    field_bytes(2, o.symbol.as_bytes(), &mut out);
    if o.def {
        tag(3, 0, &mut out);
        varint(1, &mut out);
    }
    // A field the reader skips: syntax_kind (5).
    tag(5, 0, &mut out);
    varint(3, &mut out);
    if let Some(e) = &o.enclosing {
        packed(7, e, &mut out);
    }
    out
}

fn doc(path: &str, occs: &[Occ<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    // A field the reader skips: language (4).
    field_bytes(4, b"rust", &mut out);
    field_bytes(1, path.as_bytes(), &mut out);
    for o in occs {
        field_bytes(2, &occ(o), &mut out);
    }
    out
}

fn index(docs: &[Vec<u8>]) -> Vec<u8> {
    let mut out = Vec::new();
    // Metadata (1) and external symbols (3) are skipped whole.
    field_bytes(1, b"\x0a\x03abc", &mut out);
    for d in docs {
        field_bytes(2, d, &mut out);
    }
    field_bytes(3, b"\x0a\x01x", &mut out);
    out
}

const A: &str = "rust-analyzer cargo felix 0.1.0 orders/retain().";
const B: &str = "rust-analyzer cargo felix 0.1.0 orders/purge().";
const C: &str = "rust-analyzer cargo felix 0.1.0 users/get().";
const T: &str = "rust-analyzer cargo felix 0.1.0 orders/Order#";

fn def(line: i32, symbol: &str) -> Occ<'_> {
    Occ {
        range: vec![line, 3, 9],
        symbol,
        def: true,
        enclosing: None,
    }
}

fn call(line: i32, symbol: &str) -> Occ<'_> {
    Occ {
        def: false,
        ..def(line, symbol)
    }
}

/// orders.rs: retain (line 1) calls purge; purge (line 10) calls users::get
/// and names the Order type. users.rs: get (line 1) calls retain, and a
/// local closure calls purge.
fn sample() -> Vec<u8> {
    let orders = doc(
        "src/orders.rs",
        &[
            def(0, A),
            call(2, B),
            call(3, A), // recursion: no self edge
            def(9, B),
            call(11, C),
            call(12, T), // not callable: no edge
        ],
    );
    let users = doc(
        "src/users.rs",
        &[
            Occ {
                range: vec![0, 4, 7],
                symbol: C,
                def: true,
                enclosing: Some(vec![0, 0, 5, 1]),
            },
            call(2, A),
            // After get's enclosing range ends: held by no callable.
            call(8, B),
        ],
    );
    index(&[orders, users])
}

#[test]
fn the_reader_takes_documents_occurrences_and_skips_the_rest() {
    let docs = read(&sample()).unwrap();
    assert_eq!(docs.len(), 2);
    assert_eq!(docs[0].path, "src/orders.rs");
    assert_eq!(docs[0].occurrences.len(), 6);
    assert_eq!(docs[0].occurrences[0].range, [0, 3, 0, 9]);
    assert_eq!(docs[0].occurrences[0].roles, 1);
    assert_eq!(docs[1].occurrences[0].enclosing, Some([0, 0, 5, 1]));
    assert!(callable(A) && !callable(T) && !callable("local 4"));
}

#[test]
fn the_graph_rule_gives_one_node_per_callable_and_caller_to_callee_edges() {
    let (g, skipped) = to_callgraph(&read(&sample()).unwrap(), C1).unwrap();
    let symbols: Vec<_> = g.nodes.iter().map(|n| n.symbol.as_str()).collect();
    assert_eq!(symbols, [A, B, C]);
    assert_eq!(
        (g.nodes[1].file.as_str(), g.nodes[1].line),
        ("src/orders.rs", 10)
    );
    let named: BTreeSet<(&str, &str)> = g
        .edges
        .iter()
        .map(|(a, b)| (symbols[*a as usize], symbols[*b as usize]))
        .collect();
    assert_eq!(named, BTreeSet::from([(A, B), (B, C), (C, A)]));
    assert_eq!(skipped, Skipped::default());
    // The file it writes is one the tracker and ingest accept, for that commit.
    let bytes = g.to_json();
    assert_eq!(
        crate::callgraph::parse(&bytes, Some(C1)).unwrap().to_json(),
        bytes
    );
    // The same index gives the same bytes, whatever the document order.
    let docs = read(&sample()).unwrap();
    let flipped: Vec<_> = docs.iter().rev().cloned().collect();
    assert_eq!(to_callgraph(&flipped, C1).unwrap().0.to_json(), bytes);
}

#[test]
fn a_symbol_defined_twice_counts_once_and_a_bad_one_is_skipped() {
    let long = format!("x {}().", "y".repeat(crate::work::MAX_SYMBOL));
    let docs = read(&index(&[
        doc("src/a.rs", &[def(0, A), def(5, &long)]),
        doc("src/b.rs", &[def(0, A)]),
        doc("../escape.rs", &[def(0, B)]),
    ]))
    .unwrap();
    let (g, skipped) = to_callgraph(&docs, C1).unwrap();
    assert_eq!(g.nodes.len(), 1);
    assert_eq!(
        skipped,
        Skipped {
            symbols: 2,
            repeated: 1
        }
    );
}

#[test]
fn truncated_and_forged_wire_input_is_refused() {
    let good = sample();
    // Every cut short of the whole either fails or reads a prefix of documents.
    for cut in 0..good.len() {
        if let Ok(docs) = read(&good[..cut]) {
            assert!(docs.len() <= 2);
        }
    }
    let malformed = |b: &[u8]| matches!(read(b), Err(ScipError::Malformed(_)));
    // A varint that never ends, and one over 64 bits.
    assert!(malformed(&[0x80; 11]));
    assert!(malformed(&[
        0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f
    ]));
    // Field number 0.
    assert!(malformed(&[0x02, 0x00]));
    // A length past the end, and a huge one.
    assert!(malformed(&[0x12, 0x05, 0x00]));
    let mut huge = vec![0x12];
    varint(u64::MAX >> 1, &mut huge);
    assert!(malformed(&huge));
    // Groups, both at the top and in a document.
    assert!(malformed(&[0x0b, 0x0c]));
    let mut in_doc = Vec::new();
    field_bytes(2, &[0x2b, 0x2c], &mut in_doc);
    assert!(malformed(&in_doc));
    // Documents as a varint, an occurrence symbol as a varint.
    assert!(malformed(&[0x10, 0x01]));
    let mut o = Vec::new();
    tag(2, 0, &mut o);
    varint(1, &mut o);
    let mut d = Vec::new();
    field_bytes(2, &o, &mut d);
    let mut i = Vec::new();
    field_bytes(2, &d, &mut i);
    assert!(malformed(&i));
    // A path that is not UTF-8.
    let mut d = Vec::new();
    field_bytes(1, b"\xff\xfe", &mut d);
    let mut i = Vec::new();
    field_bytes(2, &d, &mut i);
    assert!(malformed(&i));
    // A string over the limit.
    let mut d = Vec::new();
    field_bytes(1, &vec![b'a'; MAX_STRING + 1], &mut d);
    let mut i = Vec::new();
    field_bytes(2, &d, &mut i);
    assert!(malformed(&i));
    // A range of nine values.
    let mut o = Vec::new();
    packed(1, &[1; 9], &mut o);
    let mut d = Vec::new();
    field_bytes(2, &o, &mut d);
    let mut i = Vec::new();
    field_bytes(2, &d, &mut i);
    assert!(malformed(&i));
    // A range of two values is no position: the occurrence is dropped, not used.
    let mut o = Vec::new();
    packed(1, &[1, 2], &mut o);
    field_bytes(2, A.as_bytes(), &mut o);
    let mut d = Vec::new();
    field_bytes(2, &o, &mut d);
    let mut i = Vec::new();
    field_bytes(2, &d, &mut i);
    assert!(read(&i).unwrap()[0].occurrences.is_empty());
}

#[test]
fn an_oversized_file_is_refused_before_it_is_read() {
    // Zeroed pages are not touched: the size is checked before any byte is read.
    let big = vec![0u8; MAX_SCIP_BYTES + 1];
    assert_eq!(read(&big), Err(ScipError::TooLarge));
    drop(big);
    // Documents over the count limit, checked with a cheap empty document each.
    let mut many = Vec::with_capacity((MAX_DOCUMENTS + 1) * 2);
    for _ in 0..=MAX_DOCUMENTS {
        many.extend_from_slice(&[0x12, 0x00]);
    }
    assert_eq!(read(&many), Err(ScipError::TooManyDocuments));
    // Every error says what it is.
    assert!(
        ScipError::TooBig(IndexCode::TooManyNodes)
            .to_string()
            .contains("too_many_nodes")
    );
}

/// A small deterministic generator, so the mutation test needs no crate and
/// gives the same cases on every run.
struct XorShift(u64);

impl XorShift {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

#[test]
fn mutated_and_random_input_never_panics_and_any_graph_it_gives_is_valid() {
    let good = sample();
    let mut rng = XorShift(0x9e37_79b9_7f4a_7c15);
    for _ in 0..5000 {
        let mut b = good.clone();
        for _ in 0..1 + rng.next() % 4 {
            let at = (rng.next() as usize) % b.len();
            match rng.next() % 3 {
                0 => b[at] = rng.next() as u8,
                1 => {
                    b.remove(at);
                }
                _ => b.insert(at, rng.next() as u8),
            }
            if b.is_empty() {
                break;
            }
        }
        if let Ok(docs) = read(&b)
            && let Ok((g, _)) = to_callgraph(&docs, C1)
        {
            // Whatever it builds passes the one check of a call-graph file.
            let bytes = g.to_json();
            assert_eq!(
                crate::callgraph::parse(&bytes, Some(C1)).unwrap().to_json(),
                bytes
            );
        }
    }
    for _ in 0..2000 {
        let len = (rng.next() % 256) as usize;
        let b: Vec<u8> = (0..len).map(|_| rng.next() as u8).collect();
        if let Ok(docs) = read(&b) {
            let _ = to_callgraph(&docs, C1);
        }
    }
}
