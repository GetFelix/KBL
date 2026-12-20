//! WCAG 2.2 AA on the design tokens, both themes: 1.4.3 text 4.5:1, 1.4.11 control edges and
//! focus 3:1. The TypeScript page ran the same check on its tokens.

type Rgba = [f64; 4];

const CSS: &str = include_str!("../assets/tokens.css");

/// The custom properties set in the first block that `selector` opens.
fn block(selector: &str) -> Vec<(String, String)> {
    let start = CSS
        .find(&format!("{selector} {{"))
        .unwrap_or_else(|| panic!("{selector} block"));
    let open = start + CSS[start..].find('{').expect("open") + 1;
    let close = open + CSS[open..].find('}').expect("close");
    CSS[open..close]
        .split(';')
        .filter_map(|decl| {
            let decl = decl.rsplit("*/").next()?.trim();
            let (k, v) = decl.split_once(':')?;
            k.trim()
                .starts_with("--")
                .then(|| (k.trim().to_string(), v.trim().to_string()))
        })
        .collect()
}

fn parse(value: &str) -> Rgba {
    if let Some(hex) = value.strip_prefix('#')
        && hex.len() == 6
    {
        let c = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex") as f64;
        return [c(0), c(2), c(4), 1.0];
    }
    let inner = value
        .strip_prefix("rgba(")
        .or_else(|| value.strip_prefix("rgb("))
        .and_then(|v| v.strip_suffix(')'))
        .unwrap_or_else(|| panic!("a colour the check can read: {value}"));
    let n: Vec<f64> = inner
        .split(',')
        .map(|x| x.trim().parse().expect("number"))
        .collect();
    [n[0], n[1], n[2], n.get(3).copied().unwrap_or(1.0)]
}

/// A translucent colour is what the eye sees laid over the surface behind it.
fn over(top: Rgba, under: Rgba) -> Rgba {
    let a = top[3];
    let mix = |i: usize| top[i] * a + under[i] * (1.0 - a);
    [mix(0), mix(1), mix(2), 1.0]
}

fn luminance(c: Rgba) -> f64 {
    let lin = |v: f64| {
        let v = v / 255.0;
        if v <= 0.04045 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * lin(c[0]) + 0.7152 * lin(c[1]) + 0.0722 * lin(c[2])
}

fn ratio(a: Rgba, b: Rgba) -> f64 {
    let (x, y) = (luminance(a), luminance(b));
    (x.max(y) + 0.05) / (x.min(y) + 0.05)
}

fn themes() -> Vec<(&'static str, Vec<(String, String)>)> {
    let dark = block(":root");
    let mut light = dark.clone();
    light.extend(block(":root[data-theme='light']"));
    vec![("dark", dark), ("light", light)]
}

fn get(name: &str, tokens: &[(String, String)], t: &str) -> Rgba {
    let v = tokens
        .iter()
        .rev()
        .find(|(k, _)| k == t)
        .unwrap_or_else(|| panic!("{name}: {t} is not defined"));
    parse(&v.1)
}

const SURFACES: [&str; 4] = ["--bg", "--panel", "--raised", "--hover"];

#[test]
fn text_meets_4_5_to_1_on_every_surface() {
    for (name, tokens) in themes() {
        for text in [
            "--text",
            "--muted",
            "--accent-ink",
            "--danger",
            "--warn",
            "--ok",
        ] {
            for surface in SURFACES {
                let r = ratio(get(name, &tokens, text), get(name, &tokens, surface));
                assert!(r >= 4.5, "{name}: {text} on {surface} is {r:.2}");
            }
        }
    }
}

#[test]
fn text_on_the_accent_fill_and_the_soft_accent_meets_4_5_to_1() {
    for (name, tokens) in themes() {
        let g = |t: &str| get(name, &tokens, t);
        let r = ratio(g("--on-accent"), g("--accent"));
        assert!(r >= 4.5, "{name}: on-accent on accent is {r:.2}");
        for surface in ["--bg", "--panel"] {
            let r = ratio(g("--accent-ink"), over(g("--accent-soft"), g(surface)));
            assert!(
                r >= 4.5,
                "{name}: accent-ink on soft accent over {surface} is {r:.2}"
            );
        }
    }
}

#[test]
fn focus_ring_and_control_edges_meet_3_to_1() {
    for (name, tokens) in themes() {
        let g = |t: &str| get(name, &tokens, t);
        for surface in SURFACES {
            let r = ratio(g("--focus"), g(surface));
            assert!(r >= 3.0, "{name}: focus on {surface} is {r:.2}");
            let edge = ratio(over(g("--line-strong"), g(surface)), g(surface));
            assert!(edge >= 3.0, "{name}: line-strong on {surface} is {edge:.2}");
        }
    }
}

#[test]
fn a_heated_boxs_text_meets_4_5_to_1_and_its_glyph_3_to_1_on_every_step() {
    for (name, tokens) in themes() {
        let g = |t: &str| get(name, &tokens, t);
        for step in ["--heat-1", "--heat-2", "--heat-3", "--heat-4"] {
            let fill = over(g(step), g("--raised"));
            // With heat on, both lines of a box are drawn in --text (kbl.css, .arch-heat-text).
            let r = ratio(g("--text"), fill);
            assert!(r >= 4.5, "{name}: --text on {step} is {r:.2}");
            // The step glyph is a graphic, 1.4.11: 3:1.
            let r = ratio(g("--heat-glyph"), fill);
            assert!(r >= 3.0, "{name}: --heat-glyph on {step} is {r:.2}");
        }
        // Each step stands apart from the one below it.
        let l = |t: &str| luminance(over(g(t), g("--raised")));
        let steps = [
            l("--raised"),
            l("--heat-1"),
            l("--heat-2"),
            l("--heat-3"),
            l("--heat-4"),
        ];
        for w in steps.windows(2) {
            assert!(
                (w[0] - w[1]).abs() > 0.004,
                "{name}: heat steps too close: {steps:?}"
            );
        }
    }
}
