//! What OpenSearch suggests for a name it doesn't know: the known names spelled much like it.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/common/xcontent/SuggestingErrorOnUnknown.java>

use num_traits::AsPrimitive;

use crate::search::fuzzy::terms::{Rule, edits};

/// ` did you mean [name]?` for the `candidates` that share more than half their letters with `unknown`, the nearest
/// first; empty when none does.
#[must_use]
pub fn did_you_mean(unknown: &str, candidates: &[&str]) -> String {
    let mut near: Vec<(f32, &str)> = candidates
        .iter()
        .map(|candidate| (likeness(unknown, candidate), *candidate))
        .filter(|(likeness, _)| *likeness > 0.5)
        .collect();
    near.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(x.cmp(y)));
    let names: Vec<&str> = near.into_iter().map(|(_, name)| name).collect();
    match names.as_slice() {
        [] => String::new(),
        [name] => format!(" did you mean [{name}]?"),
        _ => format!(" did you mean any of [{}]?", names.join(", ")),
    }
}

/// 1 for the same text, 0 when every letter differs, as Lucene's `LevenshteinDistance`.
fn likeness(a: &str, b: &str) -> f32 {
    let (a, b): (Vec<char>, Vec<char>) = (a.chars().collect(), b.chars().collect());
    let longest = a.len().max(b.len()).max(1);
    let rule = Rule {
        max_edits: longest,
        prefix_length: 0,
        transpositions: false,
    };
    let edits: f32 = edits(&a, &b, rule).unwrap_or(longest).as_();
    let longest: f32 = longest.as_();
    1.0 - edits / longest
}

#[cfg(test)]
mod tests;
