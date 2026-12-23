//! The full-text queries whose words are queries of their own (ADR 0116): with `fuzziness` each word is a `fuzzy` query,
//! and the last word of a `match_bool_prefix` is a `prefix` one. OpenSearch puts them in one `bool`, and so does
//! [`by_word`], so that they score, count as clauses and show in `_validate/query` as that `bool` does.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/#fuzziness>
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match-bool-prefix/>

use serde_json::Value;

use super::{
    compile::text,
    full_text::{Match, Operator},
    fuzzy::{Fuzzy, Letters},
    query::{Bool, Query},
    term_pattern::{Kind, TermPattern},
};
use crate::{
    analysis::Analyzer,
    fields,
    mapping::{FieldType, Mappings},
};

/// The query that `query` stands for, or `None` when it finds whole words only, or finds none in its text.
#[must_use]
pub fn by_word(mappings: &Mappings, query: &Match) -> Option<Query> {
    let field = fields::lookup(mappings, &query.field)?;
    let analyzed_keyword = matches!(field, FieldType::Keyword) && query.analyzer.is_some();
    if query.fuzzy.is_none() && !query.last_is_prefix && !analyzed_keyword {
        return None;
    }
    let text = text(&query.query);
    // OpenSearch takes the last word for a whole one when something follows it, such as a space.
    let mut last_is_prefix = query.last_is_prefix;
    let mut words = |analyzer: Analyzer| -> Vec<String> {
        last_is_prefix = last_is_prefix && analyzer.ends_with_word(&text);
        let tokens = analyzer.analyze(&text).into_iter();
        tokens.map(|token| token.text).collect()
    };
    let words = match (field, &query.analyzer) {
        // One that does not exist is refused where whole words are.
        (FieldType::Text(_) | FieldType::Keyword, Some(name)) => {
            words(mappings.analyzers.analyzer(name)?)
        }
        (FieldType::Text(field), None) => words(field.search_analyzer()),
        (FieldType::Keyword, None) => vec![text],
        _ => {
            return query
                .fuzzy
                .is_some()
                .then(|| word(query, text, query.boost));
        }
    };
    let (last, before) = words.split_last()?;
    let boost = if before.is_empty() { query.boost } else { 1.0 };
    // OpenSearch looks `_routing` up whole here too.
    let last = if last_is_prefix && query.field != fields::ROUTING {
        Query::TermPattern(TermPattern {
            kind: Kind::Prefix,
            field: query.field.clone(),
            value: last.clone(),
            case_insensitive: false,
            boost,
        })
    } else {
        word(query, last.clone(), boost)
    };
    if before.is_empty() {
        return Some(last);
    }
    let mut clauses: Vec<Query> = before
        .iter()
        .map(|text| word(query, text.clone(), 1.0))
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
