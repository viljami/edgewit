//! Phrases, synonyms and spans as Lucene shows them.

use super::super::{
    places::Places,
    spans::{Span, whole},
};

/// `query` without its boost.
pub(super) fn query(query: &Places) -> String {
    let places: Vec<(Vec<&str>, u32)> = query
        .places
        .iter()
        .map(|place| {
            let words = place.words.iter().map(String::as_str);
            (words.collect(), place.position)
        })
        .collect();
    match (places.as_slice(), query.max_expansions) {
        // A phrase that is one run of words.
        ([(words, _)], None) if words.len() == 1 => phrase(&query.field, &places, 0),
        ([(words, _)], None) => {
            // As `SynonymQuery` sorts them.
            let mut words = words.clone();
            words.sort_unstable();
            any_word(&query.field, &words)
        }
        (_, None) => phrase(&query.field, &places, query.slop),
        (_, Some(_)) => phrase_start(&query.field, &places, query.slop),
    }
}

/// `span` in `field`.
pub(super) fn span(field: &str, span: &Span) -> String {
    let all = |parts: &[Span]| -> Vec<String> {
        parts.iter().map(|part| self::span(field, part)).collect()
    };
    match span {
        Span::Word(word) => format!("{field}:{word}"),
        Span::Start { start, .. } => format!("SpanMultiTermQueryWrapper({field}:{start}*)"),
        Span::Near(parts) => near(&all(parts), 0, true),
        Span::Any(parts) => any_span(&all(parts)),
        Span::Gap(width) => gap(whole(*width)),
    }
}

/// `words` that are one word to the score, or the one that there is.
#[must_use]
pub fn any_word(field: &str, words: &[&str]) -> String {
    let shown: Vec<String> = words.iter().map(|word| format!("{field}:{word}")).collect();
    match shown.as_slice() {
        [one] => one.clone(),
        _ => format!("Synonym({})", shown.join(" ")),
    }
}

/// The words of each place and its position, a `?` for each position that is left out.
#[must_use]
pub fn phrase(field: &str, places: &[(Vec<&str>, u32)], slop: u32) -> String {
    let mut shown: Vec<String> = Vec::with_capacity(places.len());
    let mut next = 0;
    for (words, position) in places {
        shown.extend((next..*position).map(|_| "?".to_owned()));
        next = position + 1;
        shown.push(match words.as_slice() {
            [one] => (*one).to_owned(),
            _ => format!("({})", words.join(" ")),
        });
    }
    quoted(field, &shown, slop)
}

/// As OpenSearch shows a `MultiPhrasePrefixQuery`: a `*` after each start of a word, and nothing for what is left out.
fn phrase_start(field: &str, places: &[(Vec<&str>, u32)], slop: u32) -> String {
    let mut shown: Vec<String> = places
        .iter()
        .map(|(words, _)| match words.as_slice() {
            [one] => (*one).to_owned(),
            _ => format!("({})", words.join(" ")),
        })
        .collect();
    if let (Some(shown), Some((words, _))) = (shown.last_mut(), places.last()) {
        *shown = match words.as_slice() {
            [one] => format!("{one}*"),
            _ => format!("({}*)", words.join("* ")),
        };
    }
    quoted(field, &shown, slop)
}

fn quoted(field: &str, words: &[String], slop: u32) -> String {
    let slop = match slop {
        0 => String::new(),
        slop => format!("~{slop}"),
    };
    format!("{field}:\"{}\"{slop}", words.join(" "))
}

#[must_use]
pub fn near(parts: &[String], slop: i32, in_order: bool) -> String {
    format!("spanNear([{}], {slop}, {in_order})", parts.join(", "))
}

#[must_use]
pub fn without([span, other]: &[String; 2], pre: i32, post: i32) -> String {
    format!("spanNot({span}, {other}, {pre}, {post})")
}

#[must_use]
pub fn first(span: &str, end: i32) -> String {
    format!("spanFirst({span}, {end})")
}

/// `SpanContaining` or `SpanWithin`.
#[must_use]
pub fn two(name: &str, [big, little]: &[String; 2]) -> String {
    format!("{name}({big}, {little})")
}

#[must_use]
pub fn masked(span: &str, field: &str) -> String {
    format!("mask({span}) as {field}")
}

#[must_use]
pub fn any_span(parts: &[String]) -> String {
    format!("spanOr([{}])", parts.join(", "))
}

/// Lucene leaves out the field.
#[must_use]
pub fn gap(width: i32) -> String {
    format!("SpanGap(:{width})")
}
