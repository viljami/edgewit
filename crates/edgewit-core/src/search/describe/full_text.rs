//! The queries of the `match` family as Lucene shows them.

use super::{
    boosted, constant, describe, minimum_should_match, places, presence, term, text, wordless,
};
use crate::{
    analysis::Token,
    fields,
    mapping::{FieldType, Mappings, Seeks},
    search::{
        by_word::{self, by_word},
        full_text::{Match, MatchPhrase, Operator},
        pairs,
        phrase_prefix::PhrasePrefix,
        places::{Place, Places},
        query::Query,
    },
};

/// The tokens `text` makes with `field`'s search analyzer, or `analyzer`.
pub fn tokens(
    mappings: &Mappings,
    field: &str,
    analyzer: Option<&str>,
    text: &str,
    seeks: Seeks,
) -> Option<Vec<Token>> {
    let Some(FieldType::Text(mapped)) = fields::lookup(mappings, field) else {
        return None;
    };
    let analyzer = mappings
        .query_analyzer(mapped, analyzer, seeks)
        .unwrap_or_else(|| mapped.analyzer_of(seeks));
    Some(analyzer.analyze(text))
}

pub fn matched(mappings: &Mappings, query: &Match) -> String {
    if presence::is_unmapped(mappings, &query.field) {
        return presence::unmapped(&query.field);
    }
    match by_word(mappings, query) {
        Some(Query::Ids { .. }) => return wordless(false, query.boost),
        Some(Query::MatchAll { .. }) => return wordless(true, query.boost),
        Some(words) => return describe(&words, mappings),
        None => {}
    }
    let field = &query.field;
    let Some(words) = tokens(
        mappings,
        field,
        query.analyzer.as_deref(),
        &text(&query.query),
        Seeks::Words,
    ) else {
        return boosted(term(mappings, field, &query.query), query.boost);
    };
    if words.is_empty() {
        return wordless(query.zero_terms_all, query.boost);
    }
    let terms: Vec<String> = words
        .iter()
        .map(|word| boosted(format!("{field}:{}", word.text), mappings.boost(field)))
        .collect();
    let shown = match (terms.as_slice(), query.operator) {
        ([one], _) => one.clone(),
        (_, Operator::And) => terms
            .iter()
            .map(|t| format!("+{t}"))
            .collect::<Vec<_>>()
            .join(" "),
        (_, Operator::Or) => {
            let joined = terms.join(" ");
            match query
                .minimum_should_match
                .as_deref()
                .map(|minimum| minimum_should_match(minimum, terms.len()))
                .filter(|&minimum| minimum > 0)
            {
                Some(minimum) => format!("({joined})~{minimum}"),
                None => joined,
            }
        }
    };
    boosted(shown, query.boost)
}

pub fn phrase(mappings: &Mappings, query: &MatchPhrase) -> String {
    let field = &query.field;
    if presence::is_unmapped(mappings, field) {
        return presence::unmapped(field);
    }
    let Some(words) = tokens(
        mappings,
        field,
        query.analyzer.as_deref(),
        &text(&query.query),
        Seeks::Phrase,
    ) else {
        return boosted(term(mappings, field, &query.query), query.boost);
    };
    let shown = match words.as_slice() {
        [] => return wordless(query.zero_terms_all, query.boost),
        [one] => constant(
            mappings,
            field,
            boosted(format!("{field}:{}", one.text), mappings.boost(field)),
        ),
        _ => {
            let pairs = pairs::of_words(mappings, (field, query.slop), &words, 0);
            let (field, words) = match &pairs {
                Some((path, pairs)) => (path, pairs),
                None => (field, &words),
            };
            let words = words.iter();
            let places: Vec<(Vec<&str>, u32)> = words
                .map(|word| (vec![word.text.as_str()], word.position))
                .collect();
            let shown = places::phrase(field, &places, query.slop);
            if fields::is_match_only(mappings, field) {
                in_source(field, &places, &shown)
            } else {
                shown
            }
        }
    };
    boosted(shown, query.boost)
}

/// A phrase of a `match_only_text` field: documents with all its words, whose texts are then read.
fn in_source(field: &str, places: &[(Vec<&str>, u32)], phrase: &str) -> String {
    let words = places.iter().flat_map(|(words, _)| words);
    let words: Vec<String> = words.map(|word| format!("#{field}:{word}")).collect();
    let words = words.join(" ");
    format!("SourceFieldMatchQuery (delegate query: [ {words} ], filter query: [ {phrase}])")
}

pub fn phrase_prefix(mappings: &Mappings, query: &PhrasePrefix) -> String {
    if presence::is_unmapped(mappings, &query.field) {
        return presence::unmapped(&query.field);
    }
    if let Some(query) = by_word::phrase_prefix(mappings, query) {
        return describe(&query, mappings);
    }
    let words = tokens(
        mappings,
        &query.field,
        query.analyzer.as_deref(),
        &query.query,
        Seeks::Phrase,
    );
    let words = words.unwrap_or_default();
    if words.is_empty() {
        return wordless(query.zero_terms_all, query.boost);
    }
    let words = words.into_iter();
    let query = Places {
        field: query.field.clone(),
        places: words
            .map(|word| Place {
                words: vec![word.text],
                position: word.position,
            })
            .collect(),
        slop: query.slop,
        max_expansions: Some(query.max_expansions),
        boost: query.boost,
    };
    let shown = constant(mappings, &query.field, places::query(&query));
    boosted(shown, query.boost)
}
