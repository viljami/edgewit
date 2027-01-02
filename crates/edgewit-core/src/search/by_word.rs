//! The full-text queries that stand for others. Those whose words are queries of their own (ADR 0116): with `fuzziness` each word is a `fuzzy` query,
//! and the last word of a `match_bool_prefix` is a `prefix` one. OpenSearch puts them in one `bool`, and so does
//! [`by_word`], so that they score, count as clauses and show in `_validate/query` as that `bool` does.
//! And those of which some words share a place, such as synonyms (ADR 0147).
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/#fuzziness>
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-bool-prefix/>

use serde_json::Value;

use super::{
    compile::text,
    full_text::{LongSynonyms, Match, MatchPhrase, Operator},
    fuzzy::{Fuzzy, Letters},
    phrase_prefix::{MAX_EXPANSIONS, PhrasePrefix},
    places::{Place, Places},
    query::{Bool, Query},
    runs,
    stacked::{Clauses, Leaves, Phrase, Stacked, whole},
    term_pattern::{Kind, TermPattern},
};
use crate::{
    analysis::Analyzer,
    fields,
    mapping::{FieldType, Mappings, Seeks},
};

/// The query that `query` stands for, or `None` when it finds whole words only, or finds none in its text.
#[must_use]
pub fn by_word(mappings: &Mappings, query: &Match) -> Option<Query> {
    let field = fields::lookup(mappings, &query.field)?;
    let of_value = if holds_values(field) {
        keyword_analyzer(mappings, &query.field, query.analyzer.as_deref())
    } else {
        None
    };
    let text = text(&query.query);
    let analyzer = query.analyzer.as_deref();
    if let Some(words) = stacked(mappings, &query.field, analyzer, &text, Seeks::Words) {
        let words = words.clauses(
            &OneField {
                mappings,
                field: &query.field,
                is_text: matches!(field, FieldType::Text(_)),
                query: Some(query),
                max_expansions: MAX_EXPANSIONS,
            },
            Clauses {
                operator: query.operator,
                last_is_start: query.last_is_prefix,
                long_synonyms: if matches!(field, FieldType::Text(_)) {
                    query.long_synonyms
                } else {
                    LongSynonyms::Words
                },
            },
        );
        return Some(whole(
            words,
            query.boost,
            query.minimum_should_match.as_deref(),
        ));
    }
    // Its words have a score each, as those of a `keyword` do.
    let match_only = matches!(field, FieldType::Text(text) if text.match_only);
    if query.fuzzy.is_none() && !query.last_is_prefix && of_value.is_none() && !match_only {
        return None;
    }
    // OpenSearch takes the last word for a whole one when something follows it, such as a space.
    let mut last_is_prefix = query.last_is_prefix;
    let mut words = |analyzer: Analyzer| -> Vec<String> {
        last_is_prefix = last_is_prefix && analyzer.ends_with_word(&text);
        let tokens = analyzer.analyze(&text).into_iter();
        tokens.map(|token| token.text).collect()
    };
    let words = match (field, &query.analyzer) {
        // One that does not exist is refused where whole words are.
        (field, Some(name)) if matches!(field, FieldType::Text(_)) || holds_values(field) => {
            words(mappings.analyzers.analyzer(name)?)
        }
        (FieldType::Text(field), None) => words(field.search_analyzer()),
        _ if query.last_is_prefix && refuses_starts(field, &text) => {
            let start = starting_with(&query.field, text, query.boost);
            return Some(Query::TermPattern(start));
        }
        (FieldType::Keyword, None) => match of_value {
            Some(analyzer) => words(analyzer),
            None => vec![text],
        },
        _ => {
            return query
                .fuzzy
                .is_some()
                .then(|| word(query, text, query.boost));
        }
    };
    let Some((last, before)) = words.split_last() else {
        return holds_values(field).then(|| no_words(query.zero_terms_all, query.boost));
    };
    let boost = if before.is_empty() { query.boost } else { 1.0 };
    // OpenSearch looks a metadata field up whole here too.
    let last = if last_is_prefix && mappings.is_version(&query.field) {
        // It looks for the start where such a field has nothing.
        no_words(false, boost)
    } else if last_is_prefix && fields::metadata(&query.field).is_none() {
        Query::TermPattern(starting_with(&query.field, last.clone(), boost))
    } else {
        lenient_word(field, query, last.clone(), boost)
    };
    if before.is_empty() {
        return Some(last);
    }
    let mut clauses: Vec<Query> = before
        .iter()
        .map(|text| lenient_word(field, query, text.clone(), 1.0))
        .collect();
    clauses.push(last);
    let mut all = Bool {
        minimum_should_match: query.minimum_should_match.clone(),
        boost: query.boost,
        ..Bool::default()
    };
    match query.operator {
        Operator::And => all.must = clauses,
        Operator::Or => all.should = clauses,
    }
    Some(Query::Bool(all))
}

/// Whether the type of `field` refuses a query for what starts with the last word of `text`.
fn refuses_starts(field: &FieldType, text: &str) -> bool {
    match field {
        FieldType::Completion(_) => true,
        FieldType::Binary(_)
        | FieldType::Hll(_)
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::SparseVector => Analyzer::standard().ends_with_word(text),
        _ => false,
    }
}

/// A query whose text has no words.
fn no_words(zero_terms_all: bool, boost: f32) -> Query {
    if zero_terms_all {
        Query::MatchAll { boost }
    } else {
        Query::Ids {
            values: Vec::new(),
            boost: 1.0,
        }
    }
}

/// The query that the phrase `query` stands for, or `None` when each of its words has a place of its own in a `text`
/// field.
#[must_use]
pub fn phrase(mappings: &Mappings, query: &MatchPhrase) -> Option<Query> {
    let text = text(&query.query);
    let (field, analyzer) = (query.field.as_str(), query.analyzer.as_deref());
    if let (Some(mapped), Some(name)) = (fields::lookup(mappings, field), analyzer)
        && holds_values(mapped)
        && mappings.analyzers.analyzer(name)?.finds_nothing(&text)
    {
        return Some(no_words(query.zero_terms_all, query.boost));
    }
    let stacked = stacked(mappings, field, analyzer, &text, Seeks::Phrase);
    if stacked.is_none()
        && let Some(runs) = of_runs(mappings, (field, analyzer), &text, (query.slop, None))
    {
        return Some(whole(runs, query.boost, None));
    }
    let words = stacked.or_else(|| words_of_values(mappings, field, analyzer, &text))?;
    let leaves = OneField {
        mappings,
        field,
        is_text: matches!(fields::lookup(mappings, field), Some(FieldType::Text(_))),
        query: None,
        max_expansions: MAX_EXPANSIONS,
    };
    let phrase = Phrase {
        field,
        slop: query.slop,
        max_expansions: None,
    };
    Some(whole(words.phrase(&leaves, &phrase), query.boost, None))
}

/// As [`phrase`], for a phrase whose last word is the start of one.
#[must_use]
pub fn phrase_prefix(mappings: &Mappings, query: &PhrasePrefix) -> Option<Query> {
    let field = query.field.as_str();
    let Some(FieldType::Text(_)) = fields::lookup(mappings, field) else {
        return None;
    };
    let analyzer = query.analyzer.as_deref();
    let Some(words) = stacked(mappings, field, analyzer, &query.query, Seeks::Phrase) else {
        let near = (query.slop, Some(query.max_expansions));
        let runs = of_runs(mappings, (field, analyzer), &query.query, near)?;
        return Some(whole(runs, query.boost, None));
    };
    let leaves = OneField {
        mappings,
        field,
        is_text: true,
        query: None,
        max_expansions: query.max_expansions,
    };
    let phrase = Phrase {
        field,
        slop: query.slop,
        max_expansions: Some(query.max_expansions),
    };
    Some(whole(words.phrase(&leaves, &phrase), query.boost, None))
}

/// The phrase `text` as runs of words of a `search_as_you_type` field, when it reads those. `near` is its slop, and how many
/// words its last one may stand for as the start of one.
fn of_runs(
    mappings: &Mappings,
    (field, analyzer): (&str, Option<&str>),
    text: &str,
    near: (u32, Option<usize>),
) -> Option<Query> {
    mappings.typed_parts(field)?;
    let Some(FieldType::Text(mapped)) = fields::lookup(mappings, field) else {
        return None;
    };
    let analyzer = mappings.query_analyzer(mapped, analyzer, Seeks::Phrase)?;
    let words = analyzer.analyze(text).into_iter();
    let places = Places {
        field: field.to_owned(),
        places: words
            .map(|word| Place {
                words: vec![word.text],
                position: word.position,
            })
            .collect(),
        slop: near.0,
        max_expansions: near.1,
        boost: 1.0,
    };
    let runs = runs::phrase(mappings, places);
    (runs.field != field).then_some(Query::Places(runs))
}

/// The words of `text` in `field`, when some share a place.
fn stacked(
    mappings: &Mappings,
    field: &str,
    analyzer: Option<&str>,
    text: &str,
    seeks: Seeks,
) -> Option<Stacked> {
    let analyzer = match (fields::lookup(mappings, field)?, analyzer) {
        (FieldType::Text(field), name) => mappings.query_analyzer(field, name, seeks)?,
        (field, Some(name)) if holds_values(field) => mappings.analyzers.analyzer(name)?,
        _ => return None,
    };
    Stacked::of(&analyzer, text)
}

/// The words that `analyzer` makes of `text` for a field of values, which has no phrases.
fn words_of_values(
    mappings: &Mappings,
    field: &str,
    analyzer: Option<&str>,
    text: &str,
) -> Option<Stacked> {
    let mapped = fields::lookup(mappings, field)?;
    let analyzer = keyword_analyzer(mappings, field, analyzer)?;
    holds_values(mapped)
        .then(|| Stacked::single(&analyzer, text))
        .flatten()
}

/// The analyzer that a query names, else that of the `keyword` field.
fn keyword_analyzer(mappings: &Mappings, field: &str, name: Option<&str>) -> Option<Analyzer> {
    match name {
        Some(name) => mappings.analyzers.analyzer(name),
        None => mappings.keyword_analyzer(field),
    }
}

/// Words searched in one field.
struct OneField<'a> {
    mappings: &'a Mappings,
    field: &'a str,
    is_text: bool,
    /// The query whose `fuzziness` the words have.
    query: Option<&'a Match>,
    max_expansions: usize,
}

impl OneField<'_> {
    fn places(&self, places: Vec<Place>, slop: u32, max_expansions: Option<usize>) -> Query {
        let places = Places {
            field: self.field.to_owned(),
            places,
            slop,
            max_expansions,
            boost: 1.0,
        };
        Query::Places(runs::phrase(self.mappings, places))
    }
}

impl Leaves for OneField<'_> {
    fn word(&self, text: String) -> Query {
        match self.query {
            Some(query) => word(query, text, 1.0),
            None => Query::Term {
                field: self.field.to_owned(),
                value: Value::String(text),
                boost: 1.0,
            },
        }
    }

    fn any(&self, mut words: Vec<String>) -> Query {
        if words.len() == 1 {
            return self.word(words.remove(0));
        }
        if !self.is_text {
            // A field of values has no statistics to weigh synonyms with.
            return Query::Terms {
                field: self.field.to_owned(),
                values: words.into_iter().map(Value::String).collect(),
                boost: 1.0,
            };
        }
        self.places(vec![Place { words, position: 0 }], 0, None)
    }

    fn start(&self, start: String) -> Query {
        Query::TermPattern(starting_with(self.field, start, 1.0))
    }

    fn phrase(&self, places: Vec<Place>, slop: u32) -> Query {
        self.places(places, slop, None)
    }

    fn phrase_start(&self, places: Vec<Place>, slop: u32) -> Query {
        self.places(places, slop, Some(self.max_expansions))
    }
}

fn starting_with(field: &str, start: String, boost: f32) -> TermPattern {
    TermPattern {
        kind: Kind::Prefix,
        field: field.to_owned(),
        value: start,
        case_insensitive: false,
        rewrite: None,
        boost,
    }
}

/// Whether a field holds values as they are, which the words of a query with an `analyzer` are each compared with:
/// `1 2` is `1` or `2` on a number.
fn holds_values(field: &FieldType) -> bool {
    !matches!(
        field,
        FieldType::Text(_)
            | FieldType::Completion(_)
            | FieldType::Binary(_)
            | FieldType::Hll(_)
            | FieldType::RankFeature
            | FieldType::RankFeatures
            | FieldType::SparseVector
            | FieldType::Percolator
            | FieldType::GeoPoint
            | FieldType::GeoShape(_)
            | FieldType::XyPoint
            | FieldType::XyShape(_)
            | FieldType::Object(_)
    )
}

/// Whether a word may be one that `field` cannot hold.
fn can_refuse(field: &FieldType) -> bool {
    holds_values(field) && !matches!(field, FieldType::Keyword)
}

/// As [`word`]; of a lenient query, one that `field` cannot hold finds nothing and leaves the other words be.
fn lenient_word(field: &FieldType, query: &Match, text: String, boost: f32) -> Query {
    if !query.lenient || query.fuzzy.is_some() || !can_refuse(field) {
        return word(query, text, boost);
    }
    Query::Match(Match {
        lenient: true,
        boost,
        ..Match::new(&query.field, Value::String(text))
    })
}

/// The query for the word `text` of `query`.
fn word(query: &Match, text: String, boost: f32) -> Query {
    match query.fuzzy {
        Some(options) => Query::Fuzzy(Fuzzy {
            fields: vec![(query.field.clone(), 1.0)],
            value: text,
            options,
            letters: Letters::AsGiven,
            lenient: query.lenient,
            tie_breaker: 0.0,
            boost,
        }),
        None => Query::Term {
            field: query.field.clone(),
            value: Value::String(text),
            boost,
        },
    }
}

#[cfg(test)]
mod tests;
