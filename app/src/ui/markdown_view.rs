//! Draws a parsed Markdown file (logic/markdown.rs) as elements with text in them. Nothing reads
//! a string as markup, so a file cannot add a script, a style, an image that loads, or a link
//! that goes anywhere but a web page or a mailbox. A link shows where it goes, and a repo path is
//! shown and not followed.

use dioxus::prelude::*;

use crate::logic::markdown::{Block, Href, Inline, parse_markdown};

#[component]
pub(super) fn Markdown(text: String) -> Element {
    let parsed = parse_markdown(&text);
    rsx! {
        div { class: "md",
            if parsed.blocks.is_empty() {
                p { class: "note", "Nothing to preview yet." }
            }
            {blocks(&parsed.blocks)}
            if parsed.truncated {
                p { class: "note", role: "status",
                    "The preview stops here: the file has more elements than it draws."
                }
            }
        }
    }
}

/// The file's `#` starts under the editor's own heading, so levels shift by three.
fn blocks(list: &[Block]) -> Element {
    rsx! {
        for (i, b) in list.iter().enumerate() {
            {rsx! { BlockView { key: "{i}", block: b.clone() } }}
        }
    }
}

#[component]
fn BlockView(block: Block) -> Element {
    match block {
        Block::Heading { level, c } => {
            let c = inlines(&c);
            match level + 3 {
                4 => rsx! { h4 { class: "md-heading", {c} } },
                5 => rsx! { h5 { class: "md-heading", {c} } },
                _ => rsx! { h6 { class: "md-heading", {c} } },
            }
        }
        Block::Para(c) => rsx! { p { {inlines(&c)} } },
        Block::Code { s, lang } => {
            let label = if lang.is_empty() {
                "Code".to_string()
            } else {
                format!("Code, {lang}")
            };
            rsx! {
                pre { class: "md-code", tabindex: "0", aria_label: "{label}", code { "{s}" } }
            }
        }
        Block::Quote(c) => rsx! { blockquote { {blocks(&c)} } },
        Block::Rule => rsx! { hr {} },
        Block::List { ordered, items } => {
            let rows = rsx! {
                for (i, it) in items.iter().enumerate() {
                    li { key: "{i}", {blocks(it)} }
                }
            };
            if ordered {
                rsx! { ol { {rows} } }
            } else {
                rsx! { ul { {rows} } }
            }
        }
    }
}

fn inlines(list: &[Inline]) -> Element {
    rsx! {
        for (i, n) in list.iter().enumerate() {
            {rsx! { InlineView { key: "{i}", node: n.clone() } }}
        }
    }
}

#[component]
fn InlineView(node: Inline) -> Element {
    match node {
        Inline::Text(s) => rsx! { "{s}" },
        Inline::Code(s) => rsx! { code { "{s}" } },
        Inline::Em(c) => rsx! { em { {inlines(&c)} } },
        Inline::Strong(c) => rsx! { strong { {inlines(&c)} } },
        Inline::Link { href, c } => match href {
            Href::Path { path } => rsx! {
                span { {inlines(&c)} " " code { class: "note", "({path})" } }
            },
            href => rsx! { Out { href, children: inlines(&c) } },
        },
        Inline::Image { alt, href } => {
            let label = format!(
                "Image: {}",
                if alt.is_empty() {
                    "no description"
                } else {
                    &alt
                }
            );
            match href {
                None => rsx! { span { class: "md-image", "{label}" } },
                Some(Href::Path { path }) => rsx! {
                    span { class: "md-image", "{label} " code { class: "note", "({path})" } }
                },
                Some(href) => rsx! { Out { href, children: rsx! { "{label}" } } },
            }
        }
    }
}

/// A link out, with where it goes after it.
#[component]
fn Out(href: Href, children: Element) -> Element {
    let (url, to) = match href {
        Href::Web { href, host } => (href, format!("({host})")),
        Href::Mail { href } => (href, "(email)".into()),
        Href::Path { path } => (String::new(), path),
    };
    rsx! {
        span {
            a { class: "md-link", href: "{url}", rel: "noopener noreferrer", target: "_blank", {children} }
            " "
            span { class: "note", "{to}" }
        }
    }
}
