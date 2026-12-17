//! Markdown from a repo file, as a list of typed nodes (the TypeScript page's `doc-markdown.ts`). The
//! page builds elements from these, so there is no HTML string to sanitize and raw HTML in a
//! file shows as the text it is (docs/design/spec-editor.md#rendering-libraries). Every loop is
//! linear in the input or capped, and nothing here panics on any text.

#[derive(Clone, Debug, PartialEq)]
pub enum Inline {
    Text(String),
    Code(String),
    Em(Vec<Inline>),
    Strong(Vec<Inline>),
    Link {
        href: Href,
        c: Vec<Inline>,
    },
    /// An image is never fetched: its alt text shows, and its address when it is a safe one.
    Image {
        alt: String,
        href: Option<Href>,
    },
}

#[derive(Clone, Debug, PartialEq)]
pub enum Block {
    Heading {
        level: u8,
        c: Vec<Inline>,
    },
    Para(Vec<Inline>),
    Code {
        s: String,
        lang: String,
    },
    Quote(Vec<Block>),
    List {
        ordered: bool,
        items: Vec<Vec<Block>>,
    },
    Rule,
}

/// Where a link may go: out to a web page or a mailbox, or to a file in the repo, which is
/// shown and not followed.
#[derive(Clone, Debug, PartialEq)]
pub enum Href {
    Web { href: String, host: String },
    Mail { href: String },
    Path { path: String },
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub blocks: Vec<Block>,
    /// True when the node cap cut the document short.
    pub truncated: bool,
}

pub const MAX_NODES: usize = 20_000;
const MAX_DEPTH: usize = 6;
const WINDOW: usize = 1000;
const MAX_HREF: usize = 2048;

/// Bidi controls, zero-width characters and the like: they change what a reviewer sees
/// without being seen.
pub fn is_hidden(c: char) -> bool {
    matches!(c,
        '\u{00ad}' | '\u{061c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}')
}

/// `U+200B`, as the problems list and the visible form name a character.
pub fn code_point(c: char) -> String {
    format!("U+{:04X}", c as u32)
}

/// The text with each hidden character shown as its code point, so it cannot change what a
/// person reads.
pub fn visible(s: &str) -> String {
    if !s.chars().any(is_hidden) {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars() {
        if is_hidden(c) {
            out.push('‹');
            out.push_str(&code_point(c));
            out.push('›');
        } else {
            out.push(c);
        }
    }
    out
}

/// The link's kind, or None for one that is refused. Only http, https and mailto leave the
/// page; anything else with a scheme is refused, and a plain path is a repo file.
pub fn safe_href(raw: &str) -> Option<Href> {
    let u = raw.trim();
    if u.is_empty()
        || u.chars().count() > MAX_HREF
        || u.chars().any(|c| {
            c <= '\u{0020}' || ('\u{007f}'..='\u{009f}').contains(&c) || c == '\\' || is_hidden(c)
        })
    {
        return None;
    }
    if let Some(scheme) = scheme_of(u) {
        let s = scheme.to_ascii_lowercase();
        if s == "mailto" {
            return Some(Href::Mail { href: u.into() });
        }
        if s != "http" && s != "https" {
            return None;
        }
        let rest = u[scheme.len() + 1..].strip_prefix("//")?;
        let end = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (authority, tail) = rest.split_at(end);
        // A name before an @ makes a link read as one host and go to another.
        if authority.is_empty() || authority.contains('@') || authority.starts_with(':') {
            return None;
        }
        let host = authority.to_ascii_lowercase();
        let tail = if tail.is_empty() { "/" } else { tail };
        return Some(Href::Web {
            href: format!("{s}://{host}{tail}"),
            host,
        });
    }
    // Protocol-relative, and a link into the page itself.
    if u.starts_with("//") || u.starts_with('#') {
        return None;
    }
    Some(Href::Path { path: u.into() })
}

/// `https` of `https://…`, when the text starts with a scheme.
fn scheme_of(u: &str) -> Option<&str> {
    let colon = u.find(':')?;
    let s = &u[..colon];
    let mut cs = s.chars();
    let first = cs.next()?;
    (first.is_ascii_alphabetic() && cs.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c)))
        .then_some(s)
}

struct Budget {
    n: usize,
    truncated: bool,
}

impl Budget {
    fn take(&mut self) -> bool {
        if self.n >= MAX_NODES {
            self.truncated = true;
            return false;
        }
        self.n += 1;
        true
    }
}

const ESCAPABLE: &str = "\\`*_{}[]()#+-.!<>|~\"'&";

/// The first `pat` in `s` at or after `from`, as a char index.
fn find(s: &[char], pat: &[char], from: usize) -> Option<usize> {
    if pat.is_empty() || from > s.len() {
        return None;
    }
    (from..=s.len().saturating_sub(pat.len())).find(|&i| s[i..i + pat.len()] == *pat)
}

fn text_of(s: &[char]) -> String {
    s.iter().collect()
}

fn word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// `<https://…>` or `<mailto:…>` at the start of `s`: the address and the length taken.
fn autolink(s: &[char]) -> Option<(String, usize)> {
    let lower: String = s
        .iter()
        .skip(1)
        .take(8)
        .collect::<String>()
        .to_ascii_lowercase();
    let start = ["https://", "http://", "mailto:"]
        .into_iter()
        .find(|p| lower.starts_with(p))?
        .len();
    let mut end = 1 + start;
    while end < s.len() && end - 1 < 2000 + start {
        let c = s[end];
        if c == '>' {
            break;
        }
        if c.is_whitespace() || c == '<' {
            return None;
        }
        end += 1;
    }
    (end < s.len() && s[end] == '>' && end > 1 + start).then(|| (text_of(&s[1..end]), end + 1))
}

/// Inline spans of one run of text.
fn inline(src: &[char], b: &mut Budget, depth: usize) -> Vec<Inline> {
    let mut out = Vec::new();
    let mut text = String::new();
    fn flush(out: &mut Vec<Inline>, text: &mut String, b: &mut Budget) {
        if !text.is_empty() && b.take() {
            out.push(Inline::Text(std::mem::take(text)));
        }
        text.clear();
    }
    let mut i = 0;
    while i < src.len() {
        let ch = src[i];
        if ch == '\\' && i + 1 < src.len() && ESCAPABLE.contains(src[i + 1]) {
            text.push(src[i + 1]);
            i += 2;
            continue;
        }
        if ch == '`' {
            let mut n = 1;
            while src.get(i + n) == Some(&'`') {
                n += 1;
            }
            let fence = vec!['`'; n];
            if let Some(end) = find(src, &fence, i + n)
                && end - i <= WINDOW
                && src.get(end + n) != Some(&'`')
            {
                let mut body = &src[i + n..end];
                if body.len() >= 2 && body[0] == ' ' && body[body.len() - 1] == ' ' {
                    body = &body[1..body.len() - 1];
                }
                flush(&mut out, &mut text, b);
                if b.take() {
                    out.push(Inline::Code(text_of(body)));
                }
                i = end + n;
                continue;
            }
            text.extend(fence);
            i += n;
            continue;
        }
        let image = ch == '!' && src.get(i + 1) == Some(&'[');
        if (ch == '[' || image) && depth < MAX_DEPTH {
            let open = i + usize::from(image);
            if let Some(close) = find(src, &[']', '('], open)
                && close - open <= WINDOW
                && let Some(end) = find(src, &[')'], close + 2)
                && end - close <= MAX_HREF + 64
            {
                // A title after the address is dropped; the address is what the reader needs.
                let inside = text_of(&src[close + 2..end]);
                let target = inside.split_whitespace().next().unwrap_or("").to_string();
                let unwrapped = target
                    .strip_prefix('<')
                    .and_then(|t| t.strip_suffix('>'))
                    .unwrap_or(&target);
                let label = &src[open + 1..close];
                let href = safe_href(unwrapped);
                if image {
                    flush(&mut out, &mut text, b);
                    if b.take() {
                        out.push(Inline::Image {
                            alt: visible(&text_of(label)),
                            href,
                        });
                    }
                } else if let Some(href) = href {
                    flush(&mut out, &mut text, b);
                    let c = inline(label, b, depth + 1);
                    if b.take() {
                        out.push(Inline::Link { href, c });
                    }
                } else {
                    flush(&mut out, &mut text, b);
                    out.extend(inline(label, b, depth + 1));
                    let shown: String = target.chars().take(80).collect();
                    text.push_str(&format!(" (link to {} not followed)", visible(&shown)));
                }
                i = end + 1;
                continue;
            }
        }
        if ch == '<'
            && let Some((addr, len)) = autolink(&src[i..])
            && let Some(href) = safe_href(&addr)
        {
            flush(&mut out, &mut text, b);
            if b.take() {
                out.push(Inline::Link {
                    href,
                    c: vec![Inline::Text(addr)],
                });
            }
            i += len;
            continue;
        }
        if (ch == '*' || ch == '_') && depth < MAX_DEPTH {
            let strong = src.get(i + 1) == Some(&ch);
            let mark: Vec<char> = if strong { vec![ch, ch] } else { vec![ch] };
            let from = i + mark.len();
            let prev = if i == 0 { ' ' } else { src[i - 1] };
            if let Some(end) = find(src, &mark, from)
                && end > from
                && end - from <= WINDOW
                && !src[from].is_whitespace()
                && !src[end - 1].is_whitespace()
                && (ch == '*' || !word(prev))
            {
                let c = inline(&src[from..end], b, depth + 1);
                flush(&mut out, &mut text, b);
                if b.take() {
                    out.push(if strong {
                        Inline::Strong(c)
                    } else {
                        Inline::Em(c)
                    });
                }
                i = end + mark.len();
                continue;
            }
            text.extend(&mark);
            i += mark.len();
            continue;
        }
        text.push(ch);
        i += 1;
    }
    flush(&mut out, &mut text, b);
    // Hidden characters are made visible once, in the leaves.
    out.into_iter()
        .map(|n| match n {
            Inline::Text(s) => Inline::Text(visible(&s)),
            Inline::Code(s) => Inline::Code(visible(&s)),
            n => n,
        })
        .collect()
}

/// Up to three leading spaces off, or None when there are four or more.
fn indent3(line: &str) -> Option<&str> {
    let n = line.len() - line.trim_start_matches(' ').len();
    (n <= 3).then(|| &line[n..])
}

fn heading(line: &str) -> Option<(u8, &str)> {
    let s = indent3(line)?;
    let hashes = s.len() - s.trim_start_matches('#').len();
    if !(1..=6).contains(&hashes) {
        return None;
    }
    let rest = &s[hashes..];
    if !rest.is_empty() && !rest.starts_with([' ', '\t']) {
        return None;
    }
    let mut body = rest.trim_end_matches([' ', '\t']);
    // A closing run of #, after a space.
    let closed = body.trim_end_matches('#');
    if closed.len() < body.len() && (closed.is_empty() || closed.ends_with([' ', '\t'])) {
        body = closed;
    }
    Some((hashes as u8, body.trim()))
}

fn rule(line: &str) -> bool {
    let Some(s) = indent3(line) else {
        return false;
    };
    let Some(m) = s.chars().next().filter(|c| "-*_".contains(*c)) else {
        return false;
    };
    s.chars().all(|c| c == m || c == ' ' || c == '\t') && s.chars().filter(|&c| c == m).count() >= 3
}

/// A fence's mark and language.
fn fence(line: &str) -> Option<(String, String)> {
    let s = indent3(line)?;
    let m = s.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = s.chars().take_while(|&c| c == m).count();
    if n < 3 {
        return None;
    }
    let rest = &s[n..];
    if rest.contains('`') {
        return None;
    }
    let lang: String = rest
        .trim_start_matches([' ', '\t'])
        .chars()
        .take_while(|c| !c.is_whitespace())
        .collect();
    Some((m.to_string().repeat(n), lang))
}

fn closes(line: &str, mark: &str) -> bool {
    let t = line.trim();
    t.starts_with(mark) && t.chars().all(|c| c == '`' || c == '~')
}

/// A list item's marker kind (true for numbered) and its text.
fn item(line: &str) -> Option<(bool, &str)> {
    let s = indent3(line)?;
    let (ordered, after) = if let Some(r) = s.strip_prefix(['-', '*', '+']) {
        (false, r)
    } else {
        let digits = s.len() - s.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        if !(1..=9).contains(&digits) {
            return None;
        }
        (true, s[digits..].strip_prefix(['.', ')'])?)
    };
    if !after.starts_with([' ', '\t']) {
        return None;
    }
    Some((ordered, after.trim_start_matches([' ', '\t'])))
}

fn indented_code(line: &str) -> bool {
    line.starts_with("    ") || line.starts_with('\t')
}

/// Two or more spaces or a tab, then text: a line that goes on a list item.
fn continues(line: &str) -> bool {
    let spaces = line.len() - line.trim_start_matches(' ').len();
    let rest = if spaces >= 2 {
        &line[spaces..]
    } else if let Some(r) = line.strip_prefix('\t') {
        r
    } else {
        return false;
    };
    rest.chars().next().is_some_and(|c| !c.is_whitespace())
}

fn dedent(line: &str) -> &str {
    if let Some(r) = line.strip_prefix('\t') {
        return r;
    }
    let spaces = (line.len() - line.trim_start_matches(' ').len()).min(4);
    if spaces >= 2 { &line[spaces..] } else { line }
}

fn blocks(lines: &[&str], b: &mut Budget, depth: usize) -> Vec<Block> {
    let mut out = Vec::new();
    let mut add = |x: Block, b: &mut Budget| {
        if b.take() {
            out.push(x);
        }
    };
    let mut i = 0;
    while i < lines.len() && !b.truncated {
        let line = lines[i];
        if line.trim().is_empty() {
            i += 1;
            continue;
        }
        if let Some((mark, lang)) = fence(line) {
            let mut body = Vec::new();
            i += 1;
            while i < lines.len() && !closes(lines[i], &mark) {
                body.push(lines[i]);
                i += 1;
            }
            i += 1;
            let lang: String = visible(&lang).chars().take(30).collect();
            add(
                Block::Code {
                    s: visible(&body.join("\n")),
                    lang,
                },
                b,
            );
            continue;
        }
        if let Some((level, text)) = heading(line) {
            let c = inline(&text.chars().collect::<Vec<_>>(), b, 0);
            add(Block::Heading { level, c }, b);
            i += 1;
            continue;
        }
        if rule(line) {
            add(Block::Rule, b);
            i += 1;
            continue;
        }
        if indented_code(line) {
            let mut body = Vec::new();
            while i < lines.len() && (indented_code(lines[i]) || lines[i].trim().is_empty()) {
                let l = lines[i];
                body.push(
                    l.strip_prefix("    ")
                        .or_else(|| l.strip_prefix('\t'))
                        .unwrap_or(l),
                );
                i += 1;
            }
            let s = body.join("\n");
            add(
                Block::Code {
                    s: visible(s.trim_end_matches('\n')),
                    lang: String::new(),
                },
                b,
            );
            continue;
        }
        if line.trim_start().starts_with('>') && depth < MAX_DEPTH {
            let mut body = Vec::new();
            while i < lines.len()
                && !lines[i].trim().is_empty()
                && lines[i].trim_start().starts_with('>')
            {
                let l = &lines[i].trim_start()[1..];
                body.push(l.strip_prefix(' ').unwrap_or(l));
                i += 1;
            }
            let c = blocks(&body, b, depth + 1);
            add(Block::Quote(c), b);
            continue;
        }
        if let Some((ordered, _)) = item(line)
            && depth < MAX_DEPTH
        {
            let mut items = Vec::new();
            while i < lines.len() && !b.truncated {
                let Some((o, first)) = item(lines[i]) else {
                    break;
                };
                if o != ordered {
                    break;
                }
                let mut body = vec![first];
                i += 1;
                // Lines indented under the marker, and one blank line between them, belong to
                // the item.
                while i < lines.len()
                    && (continues(lines[i])
                        || (lines[i].trim().is_empty()
                            && lines.get(i + 1).is_some_and(|n| continues(n))))
                {
                    body.push(dedent(lines[i]));
                    i += 1;
                }
                if b.take() {
                    items.push(blocks(&body, b, depth + 1));
                }
            }
            add(Block::List { ordered, items }, b);
            continue;
        }
        let mut para: Vec<&str> = Vec::new();
        while i < lines.len()
            && !lines[i].trim().is_empty()
            && !(!para.is_empty()
                && (heading(lines[i]).is_some()
                    || fence(lines[i]).is_some()
                    || rule(lines[i])
                    || lines[i].trim_start().starts_with('>')
                    || item(lines[i]).is_some()))
        {
            para.push(lines[i].trim());
            i += 1;
        }
        let c = inline(&para.join(" ").chars().collect::<Vec<_>>(), b, 0);
        add(Block::Para(c), b);
    }
    out
}

/// Front matter is not shown: a leading `---` block that closes within its first 100 lines.
fn without_front_matter<'a>(lines: &'a [&'a str]) -> &'a [&'a str] {
    if lines.first().map(|l| l.trim_end()) != Some("---") {
        return lines;
    }
    match lines
        .iter()
        .skip(1)
        .take(100)
        .position(|l| matches!(l.trim_end(), "---" | "..."))
    {
        Some(end) => &lines[(end + 2).min(lines.len())..],
        None => lines,
    }
}

/// Parses a Markdown file. Never panics, and stops adding nodes at the cap.
/// The lines with each one that is only an HTML comment, such as a `<!-- kbl: D3 -->` marker,
/// made blank, since a rendered file does not show it. Lines inside a code fence stay.
fn without_comments(lines: Vec<&str>) -> Vec<&str> {
    let mut fence: Option<char> = None;
    lines
        .into_iter()
        .map(|l| {
            let t = l.trim_start();
            let indent = l.len() - t.len();
            let mark = t.chars().next().filter(|c| *c == '`' || *c == '~');
            if indent <= 3
                && let Some(c) = mark
                && t.starts_with(&c.to_string().repeat(3))
            {
                fence = match fence {
                    None => Some(c),
                    Some(f) if f == c => None,
                    f => f,
                };
                return l;
            }
            let t = t.trim_end();
            if fence.is_none() && t.starts_with("<!--") && t.ends_with("-->") && t.len() >= 7 {
                ""
            } else {
                l
            }
        })
        .collect()
}

pub fn parse_markdown(text: &str) -> Parsed {
    let mut b = Budget {
        n: 0,
        truncated: false,
    };
    let text = text.replace("\r\n", "\n").replace('\r', "\n");
    let all: Vec<&str> = without_comments(text.split('\n').collect());
    let lines = without_front_matter(&all);
    Parsed {
        blocks: blocks(lines, &mut b, 0),
        truncated: b.truncated,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Inline {
        Inline::Text(s.into())
    }

    #[test]
    fn only_web_and_mail_links_leave_the_page() {
        assert_eq!(
            safe_href("https://Example.com"),
            Some(Href::Web {
                href: "https://example.com/".into(),
                host: "example.com".into()
            })
        );
        assert_eq!(
            safe_href("mailto:a@b.c"),
            Some(Href::Mail {
                href: "mailto:a@b.c".into()
            })
        );
        for bad in [
            "javascript:alert(1)",
            "https://user@evil.com",
            "//evil.com",
            "#top",
            "data:text/html,x",
            "https://a.com/\u{202e}x",
            "",
        ] {
            assert_eq!(safe_href(bad), None, "{bad}");
        }
        assert_eq!(
            safe_href("docs/api.yaml"),
            Some(Href::Path {
                path: "docs/api.yaml".into()
            })
        );
    }

    #[test]
    fn a_marker_does_not_show() {
        let p = parse_markdown("## View\n<!-- kbl: D1 -->\n\nText.\n\n```\n<!-- kept -->\n```");
        assert_eq!(p.blocks.len(), 3);
        assert!(matches!(&p.blocks[2], Block::Code { s, .. } if s == "<!-- kept -->"));
    }

    #[test]
    fn blocks_read_as_the_typescript_reads_them() {
        let p = parse_markdown(
            "---\ntitle: x\n---\n# Saved *views* #\n\nA para\nthat wraps.\n\n- one\n- two\n  more\n\n1. first\n\n> quoted\n\n```rust\nlet a = 1;\n```\n\n***\n\n    indented",
        );
        assert!(!p.truncated);
        assert_eq!(
            p.blocks[0],
            Block::Heading {
                level: 1,
                c: vec![text("Saved "), Inline::Em(vec![text("views")])]
            }
        );
        assert_eq!(p.blocks[1], Block::Para(vec![text("A para that wraps.")]));
        assert_eq!(
            p.blocks[2],
            Block::List {
                ordered: false,
                items: vec![
                    vec![Block::Para(vec![text("one")])],
                    vec![Block::Para(vec![text("two more")])]
                ]
            }
        );
        assert!(matches!(&p.blocks[3], Block::List { ordered: true, .. }));
        assert_eq!(
            p.blocks[4],
            Block::Quote(vec![Block::Para(vec![text("quoted")])])
        );
        assert_eq!(
            p.blocks[5],
            Block::Code {
                s: "let a = 1;".into(),
                lang: "rust".into()
            }
        );
        assert_eq!(p.blocks[6], Block::Rule);
        assert_eq!(
            p.blocks[7],
            Block::Code {
                s: "indented".into(),
                lang: String::new()
            }
        );
    }

    #[test]
    fn inline_spans_links_and_hidden_characters() {
        let p = parse_markdown(
            "`a b` **b** 2 * 3 * 4 snake_case_name [site](https://a.com \"t\") [js](javascript:x) ![pic](img.png) <https://b.org/x> \\*no\\* z\u{200b}w",
        );
        let Block::Para(c) = &p.blocks[0] else {
            panic!("{:?}", p.blocks)
        };
        assert_eq!(c[0], Inline::Code("a b".into()));
        assert_eq!(c[2], Inline::Strong(vec![text("b")]));
        assert_eq!(c[3], text(" 2 * 3 * 4 snake_case_name "));
        assert!(
            matches!(&c[4], Inline::Link { href: Href::Web { host, .. }, .. } if host == "a.com")
        );
        assert_eq!(c[5], text(" "));
        assert_eq!(c[6], text("js"));
        assert!(
            matches!(&c[7], Inline::Text(s) if s.starts_with(" (link to javascript:x not followed) "))
        );
        assert!(
            matches!(&c[8], Inline::Image { alt, href: Some(Href::Path { path }) } if alt == "pic" && path == "img.png")
        );
        assert!(matches!(&c[10], Inline::Link { c, .. } if c == &vec![text("https://b.org/x")]));
        assert_eq!(c[11], text(" *no* z‹U+200B›w"));
    }

    #[test]
    fn a_huge_file_stops_at_the_cap() {
        let big = "a\n\n".repeat(MAX_NODES + 10);
        let p = parse_markdown(&big);
        assert!(p.truncated);
        assert!(p.blocks.len() <= MAX_NODES);
        // Unclosed marks and a fence to the end never panic.
        let p = parse_markdown("[a](\n**x\n```\nno end");
        assert!(!p.blocks.is_empty());
    }
}
