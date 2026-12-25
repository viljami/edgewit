//! What OpenSearch suggests for a name it doesn't know: the known names spelled much like it.
//! <https://github.com/opensearch-project/OpenSearch/blob/3.10.1/server/src/main/java/org/opensearch/common/xcontent/SuggestingErrorOnUnknown.java>

use num_traits::AsPrimitive;

use crate::{
    error::{ErrorKind, IndexError},
    json_tree::{Field, Pos},
    search::fuzzy::terms::{Rule, edits},
};

pub mod known;

/// ` did you mean [name]?` for the `candidates` that share more than half their letters with `unknown`, the nearest
/// first; empty when none does.
#[must_use]
pub fn did_you_mean(unknown: &str, candidates: &[&str]) -> String {
    nearest(unknown, candidates, 0.5)
}

/// OpenSearch's error for the unknown setting `key` of an index. It suggests what has more than seven letters in ten.
#[must_use]
pub fn unknown_setting(key: &str) -> IndexError {
    let near = nearest(key, &known::settings(), 0.7);
    let hint = if near.is_empty() {
        " please check that any required plugins are installed, or check the breaking changes documentation for removed \
         settings"
    } else {
        &near
    };
    IndexError::settings(format!("unknown setting [{key}]{hint}"))
}

fn nearest(unknown: &str, candidates: &[&str], least: f32) -> String {
    // OpenSearch knows it and Edgewit does not: nothing is spelled wrong.
    if candidates.contains(&unknown) {
        return String::new();
    }
    let mut near: Vec<(f32, &str)> = candidates
        .iter()
        .map(|candidate| (likeness(unknown, candidate), *candidate))
        .filter(|(likeness, _)| *likeness > least)
        .collect();
    near.sort_by(|(a, x), (b, y)| b.total_cmp(a).then(x.cmp(y)));
    near.dedup();
    let names: Vec<&str> = near.into_iter().map(|(_, name)| name).collect();
    match names.as_slice() {
        [] => String::new(),
        [name] => format!(" did you mean [{name}]?"),
        _ => format!(" did you mean any of [{}]?", names.join(", ")),
    }
}

/// OpenSearch's error for a `field` that the object read by `parser` does not have.
#[must_use]
pub fn unknown_field(parser: &str, field: &Field) -> IndexError {
    unknown_among(parser, field, &known::object(parser))
}

/// [`unknown_field`] for an object with the fields `known`.
#[must_use]
pub fn unknown_among(parser: &str, field: &Field, known: &[&str]) -> IndexError {
    let hint = did_you_mean(&field.name, known);
    let what = format!("unknown field [{}]{hint}", field.name);
    IndexError::x_content(field.pos, parser, &what, None)
}

/// OpenSearch's error for a `name`, with its value at `pos`, that its registry does not have. It says `what` first.
#[must_use]
pub fn unregistered(what: &str, name: &str, pos: Pos, known: &[&str]) -> IndexError {
    let hint = did_you_mean(name, known);
    IndexError::parsing(format!("{what} [{name}]{hint}"), pos).with_caused_by(not_found(name, pos))
}

/// The cause of [`unregistered`].
#[must_use]
pub fn not_found(name: &str, Pos { line, col }: Pos) -> IndexError {
    let why = format!("[{line}:{col}] unknown field [{name}]");
    IndexError::of(ErrorKind::NamedObjectNotFoundException, why)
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
