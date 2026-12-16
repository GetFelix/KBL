//! The view in the address. Links made by the TypeScript page still open the same view here:
//! a bare address is Home, `?view=inbox` is Needs you, and an address that asks the list for
//! something (a search, a filter, a layout or a grouping) opens All work. Filters and saved
//! views come with the list.

/// Which items are shown: the home overview, all of them, only the ones a link holds back, or
/// what needs the viewer. `Features` lists no items: it is the feature spaces.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Home,
    All,
    Blocked,
    Inbox,
    Features,
}

impl View {
    pub const NAV: [View; 5] = [
        View::Home,
        View::All,
        View::Inbox,
        View::Blocked,
        View::Features,
    ];

    pub fn key(self) -> &'static str {
        match self {
            View::Home => "home",
            View::All => "all",
            View::Blocked => "blocked",
            View::Inbox => "inbox",
            View::Features => "features",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            View::Home => "Home",
            View::All => "All work",
            View::Blocked => "Blocked",
            View::Inbox => "Needs you",
            View::Features => "Features",
        }
    }
}

/// The parameters the list reads. Any of them in an address with no view opens All work.
const LIST_PARAMS: [&str; 8] = [
    "layout", "q", "group", "source", "tier", "repo", "stage", "view",
];

/// A query string as ordered pairs, decoded the way `URLSearchParams` decodes them.
pub fn parse_query(search: &str) -> Vec<(String, String)> {
    search
        .trim_start_matches('?')
        .split('&')
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (k, v) = p.split_once('=').unwrap_or((p, ""));
            (decode(k), decode(v))
        })
        .collect()
}

/// Pairs back into a query string, encoded the way `URLSearchParams` encodes them.
pub fn write_query(pairs: &[(String, String)]) -> String {
    pairs
        .iter()
        .map(|(k, v)| format!("{}={}", encode(k), encode(v)))
        .collect::<Vec<_>>()
        .join("&")
}

fn decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => out.push(b' '),
            b'%' if i + 2 < bytes.len() => {
                match u8::from_str_radix(
                    std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("zz"),
                    16,
                ) {
                    Ok(b) => {
                        out.push(b);
                        i += 2;
                    }
                    Err(_) => out.push(b'%'),
                }
            }
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn encode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'*' | b'-' | b'.' | b'_' => {
                out.push(b as char)
            }
            b' ' => out.push('+'),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

fn get<'a>(pairs: &'a [(String, String)], key: &str) -> Option<&'a str> {
    pairs
        .iter()
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.as_str())
        .filter(|v| !v.is_empty())
}

/// Reads the view from a query string. A bare address is Home; an unknown view, or an address
/// with no view that asks the list for something, is All work. The board's old `view=board` is All work too.
pub fn decode_view(search: &str) -> View {
    let q = parse_query(search);
    match get(&q, "view") {
        Some("home") => View::Home,
        Some("blocked") => View::Blocked,
        Some("inbox") => View::Inbox,
        Some("features") => View::Features,
        Some(_) => View::All,
        None if LIST_PARAMS.iter().any(|k| get(&q, k).is_some()) => View::All,
        None => View::Home,
    }
}

/// Writes `view` into `search`, keeping every parameter the list does not read. Home is the
/// bare address and Features names itself alone; the others keep the list's parameters.
pub fn encode_view(search: &str, view: View) -> String {
    let mut q = parse_query(search);
    match view {
        View::Home | View::Features => {
            q.retain(|(k, _)| !LIST_PARAMS.contains(&k.as_str()));
            if view == View::Features {
                q.push(("view".into(), "features".into()));
            }
        }
        _ => {
            q.retain(|(k, _)| k != "view");
            let asks = LIST_PARAMS.iter().any(|k| get(&q, k).is_some());
            if view != View::All || !asks {
                q.push(("view".into(), view.key().into()));
            }
        }
    }
    write_query(&q)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_from_the_typescript_page_open_the_same_view() {
        assert_eq!(decode_view(""), View::Home);
        assert_eq!(decode_view("?view=inbox"), View::Inbox);
        assert_eq!(decode_view("view=board"), View::All);
        assert_eq!(decode_view("q=login"), View::All);
        assert_eq!(decode_view("gateway=wss%3A%2F%2Fx&room=r"), View::Home);
    }

    #[test]
    fn a_plain_view_has_a_plain_address() {
        assert_eq!(encode_view("room=r&view=inbox&q=x", View::Home), "room=r");
        assert_eq!(
            encode_view("room=r", View::Features),
            "room=r&view=features"
        );
        assert_eq!(encode_view("room=r", View::All), "room=r&view=all");
        assert_eq!(encode_view("q=a+b", View::All), "q=a+b");
        assert_eq!(encode_view("", View::Blocked), "view=blocked");
    }

    #[test]
    fn values_survive_a_round_trip() {
        let q = parse_query("gateway=wss%3A%2F%2Fkbl.example%2Fws&q=a+b%25");
        assert_eq!(q[0].1, "wss://kbl.example/ws");
        assert_eq!(q[1].1, "a b%");
        assert_eq!(
            write_query(&q),
            "gateway=wss%3A%2F%2Fkbl.example%2Fws&q=a+b%25"
        );
    }
}
