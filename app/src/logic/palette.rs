//! What the command palette lists and in what order. From the TypeScript page's `palette.ts`.

/// One palette entry.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    /// Unique within one palette list.
    pub key: String,
    pub label: String,
    /// A second line of context, such as an item's stage.
    pub hint: Option<String>,
    pub section: &'static str,
}

/// Scores `label` for `query`: higher is better, -1 is no match. A substring beats a scattered
/// match, and a match at a word start beats one inside a word, so "rea" finds "Ready" before
/// "thread". Case and extra spaces are ignored.
pub fn score(label: &str, query: &str) -> i64 {
    let q: Vec<char> = query
        .trim()
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .collect();
    if q.is_empty() {
        return 0;
    }
    let l: Vec<char> = label.to_lowercase().chars().collect();
    if let Some(at) = (0..=l.len().saturating_sub(q.len()))
        .find(|&at| l.len() >= q.len() && l[at..at + q.len()] == q[..])
    {
        let start = at == 0 || l[at - 1] == ' ';
        return if start { 300 } else { 200 } - at as i64;
    }
    // Every query character in order, spaces skipped: forgiving of a dropped letter.
    let mut i = 0;
    for ch in &l {
        if i < q.len() && (*ch == q[i] || q[i] == ' ') {
            i += 1;
        }
    }
    if i >= q.len() {
        100 - l.len() as i64
    } else {
        -1
    }
}

/// The entries that match `query`, best first; ties keep their given order.
pub fn rank(entries: &[Entry], query: &str) -> Vec<Entry> {
    let mut scored: Vec<(i64, usize, &Entry)> = entries
        .iter()
        .enumerate()
        .map(|(i, e)| (score(&e.label, query).max(score(&e.key, query)), i, e))
        .filter(|(s, _, _)| *s >= 0)
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)));
    scored.into_iter().map(|(_, _, e)| e.clone()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn e(label: &str, key: &str) -> Entry {
        Entry {
            key: key.into(),
            label: label.into(),
            hint: None,
            section: "Commands",
        }
    }

    fn labels(v: Vec<Entry>) -> Vec<String> {
        v.into_iter().map(|e| e.label).collect()
    }

    #[test]
    fn a_word_start_match_ranks_above_a_match_inside_a_word() {
        let got = rank(&[e("a thread", "a thread"), e("Ready", "Ready")], "rea");
        assert_eq!(labels(got), ["Ready", "a thread"]);
    }

    #[test]
    fn a_dropped_letter_or_odd_spacing_still_finds_the_command() {
        assert!(score("Show keyboard shortcuts", "shw kbd") >= 0);
        assert!(score("Search items", "  SEARCH ") >= 0);
        assert_eq!(score("Search items", "xyz"), -1);
    }

    #[test]
    fn an_empty_query_keeps_the_given_order() {
        assert_eq!(labels(rank(&[e("b", "b"), e("a", "a")], "")), ["b", "a"]);
    }

    #[test]
    fn an_item_is_found_by_its_id_as_well_as_its_title() {
        let got = rank(
            &[
                e("reads miss a fresh write", "item:r1"),
                e("other", "item:c2"),
            ],
            "r1",
        );
        assert_eq!(
            got.into_iter().map(|e| e.key).collect::<Vec<_>>(),
            ["item:r1"]
        );
    }
}
