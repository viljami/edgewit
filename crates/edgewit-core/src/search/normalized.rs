//! What a query looks for in a `keyword` field with a normalizer, whose terms are normalized too (ADR 0155).

use std::borrow::Cow;

use serde_json::Value;

use super::{
    compile::text,
    query::Range,
    term_pattern::{Kind, TermPattern},
};
use crate::{analysis::normalizer::Normalizer, mapping::Mappings};

/// `query` as its field's normalizer writes it. The wildcards of a pattern stay; a regular expression is normalized as if
/// it were text, as in OpenSearch.
#[must_use]
pub fn pattern<'a>(mappings: &Mappings, query: &'a TermPattern) -> Cow<'a, TermPattern> {
    let Some(normalizer) = mappings.normalizer(&query.field) else {
        return Cow::Borrowed(query);
    };
    let value = if query.kind == Kind::Wildcard {
        around_wildcards(&query.value, normalizer)
    } else {
        normalizer.normalize(&query.value)
    };
    Cow::Owned(TermPattern {
        value,
        ..query.clone()
    })
}

/// `query` with its bounds as its field's normalizer writes them.
#[must_use]
pub fn range<'a>(mappings: &Mappings, query: &'a Range) -> Cow<'a, Range> {
    let Some(normalizer) = mappings.normalizer(&query.field) else {
        return Cow::Borrowed(query);
    };
    let mut range = query.clone();
    let bounds = [&mut range.gte, &mut range.gt, &mut range.lte, &mut range.lt];
    for bound in bounds.into_iter().flatten() {
        *bound = Value::String(normalizer.normalize(&text(bound)));
    }
    Cow::Owned(range)
}

/// `pattern` with the text between its wildcards and escaped characters normalized.
fn around_wildcards(pattern: &str, normalizer: &Normalizer) -> String {
    let mut out = String::with_capacity(pattern.len());
    let mut chunk = String::new();
    let mut letters = pattern.chars();
    while let Some(letter) = letters.next() {
        let kept = match letter {
            '*' | '?' => letter.to_string(),
            '\\' => {
                let Some(escaped) = letters.next() else {
                    chunk.push(letter);
                    break;
                };
                format!("\\{escaped}")
            }
            _ => {
                chunk.push(letter);
                continue;
            }
        };
        if !chunk.is_empty() {
            out.push_str(&normalizer.normalize(&chunk));
            chunk.clear();
        }
        out.push_str(&kept);
    }
    if !chunk.is_empty() {
        out.push_str(&normalizer.normalize(&chunk));
    }
    out
}

#[cfg(test)]
mod tests;
