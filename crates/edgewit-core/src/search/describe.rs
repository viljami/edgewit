//! A query as Lucene's `Query.toString` shows it in OpenSearch 3, for `_validate/query`'s `explanation` and
//! `_explain`'s descriptions (ADR 0045): `t:quick`, `ConstantScore(k:a)`, `+a -b c #d`, `(x)^2.0`, and the
//! `IndexOrDocValuesQuery` and `ApproximateScoreQuery` that OpenSearch builds for numbers. Queries whose Lucene form
//! Edgewit does not reproduce are shown by their OpenSearch name and body fields instead.

use std::{borrow::Cow, collections::BTreeSet};

use serde_json::Value;

use super::{
    by_word::{self, by_word},
    compile::Context,
    covering::{NUM_TERMS, Needed, TermsSet},
    full_text::{Match, MatchPhrase, Operator},
    fuzzy::Fuzzy,
    match_none::REASON,
    normalized, pairs,
    phrase_prefix::PhrasePrefix,
    places::{Place, Places},
    query::{Bool, Query},
    runs,
    term_pattern::{Kind, TermPattern},
};
use crate::{
    analysis::Token,
    fields,
    mapping::{FieldType, Mappings, Seeks},
};

pub mod places;
mod range;
mod ranges;

const MATCH_ALL: &str =
    "ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*))";

/// `query` with a `query_string` (such as `q=`) expanded into the queries it stands for on the index of `ctx`, so
/// that [`describe`] can show it as Lucene does.
#[must_use]
pub fn expanded<'a>(query: &'a Query, ctx: &Context<'_>) -> Cow<'a, Query> {
    match query {
        Query::QueryString(inner) => {
            super::query_string::expand(ctx, inner).map_or(Cow::Borrowed(query), Cow::Owned)
        }
        _ => Cow::Borrowed(query),
    }
}

/// `query` on an index with `mappings`, as Lucene shows it.
#[must_use]
pub fn describe(query: &Query, mappings: &Mappings) -> String {
    match query {
        Query::MatchAll { boost } => boosted(MATCH_ALL.to_owned(), *boost),
        Query::Term {
            field,
            value,
            boost,
        } => boosted(term(mappings, field, value), *boost),
        Query::Terms {
            field,
            values,
            boost,
        } => {
            let shown = ranges::terms(mappings, field, values);
            boosted(
                shown.unwrap_or_else(|| terms(mappings, field, values)),
                *boost,
            )
        }
        Query::TermsSet(query) => covering(mappings, query),
        Query::Range(asked) => {
            let asked = normalized::range(mappings, asked);
            boosted(range::range(mappings, &asked), asked.boost)
        }
        Query::Exists { field, boost } => boosted(constant_exists(mappings, field), *boost),
        Query::Ids { values, boost } => boosted(format!("_id:({})", values.join(" ")), *boost),
        Query::Bool(query) => boolean(mappings, query),
        Query::Match(query) => matched(mappings, query),
        Query::MatchPhrase(query) => match by_word::phrase(mappings, query) {
            Some(query) => describe(&query, mappings),
            None => phrase(mappings, query),
        },
        Query::TermPattern(query) => pattern(mappings, query),
        Query::Fuzzy(query) => boosted(near(mappings, query), query.boost),
        Query::ConstantScore { filter, boost } => boosted(
            format!("ConstantScore({})", describe(filter, mappings)),
            *boost,
        ),
        Query::DisMax {
            queries,
            tie_breaker,
            boost,
        } => boosted(best(mappings, queries, *tie_breaker), *boost),
        // Without the fields that the user may not see.
        Query::AllFields(query) | Query::Outside(query) => describe(query, mappings),
        Query::MatchNone => format!("MatchNoDocsQuery(\"{REASON}\")"),
        Query::Boosting(query) => boosted(
            format!(
                "FunctionScoreQuery({}, scored by boost(queryboost(score({}))^{}))",
                describe(&query.positive, mappings),
                describe(&query.negative, mappings),
                java_float(query.negative_boost)
            ),
            query.boost,
        ),
        Query::FunctionScore(query) => boosted(
            format!(
                "function score ({}, functions: [{}])",
                describe(&query.query, mappings),
                "{}".repeat(query.functions.len())
            ),
            query.boost,
        ),
        Query::Blended(query) => {
            let shown: Vec<String> = query
                .each()
                .map(|(field, word, boost)| boosted(format!("{field}:{word}"), boost))
                .collect();
            format!("({})", shown.join(" | "))
        }
        Query::Places(query) => boosted(
            constant(mappings, &query.field, places::query(query)),
            query.boost,
        ),
        Query::Spans(query) => boosted(places::span(&query.field, &query.span), query.boost),
        Query::MultiMatch(_) => "multi_match".to_owned(),
        Query::QueryString(query) => format!("query_string({})", query.query),
        Query::PhrasePrefix(query) => phrase_prefix(mappings, query),
        Query::Nested(query) => boosted(
            format!(
                "ToParentBlockJoinQuery ({})",
                describe(&query.query, mappings)
            ),
            query.boost,
        ),
        // Lucene shows nothing for it.
        Query::Knn(query) => boosted(String::new(), query.boost),
        Query::ScriptScore(query) => boosted(
            format!(
                "script_score ({}, {})",
                describe(&query.query, mappings),
                query.script.source
            ),
            query.boost,
        ),
        Query::RankFeature(query) => super::rank_feature::describe(mappings, query),
        Query::Percolate(query) => super::percolate::describe(mappings, query),
        Query::Related(query) => super::related::describe::related(mappings, query),
        Query::ParentId(query) => super::related::describe::children(mappings, query),
        Query::Geo { field, .. } => format!("geo({field})"),
        Query::Shape(query) => boosted(format!("geo_shape({})", query.field), query.boost),
    }
}

/// An `exists` query, which looks for the field's name in a document where the field keeps no doc values.
fn constant_exists(mappings: &Mappings, field: &str) -> String {
    let is_text = matches!(fields::lookup(mappings, field), Some(FieldType::Text(_)));
    if is_text || mappings.has_doc_values(field) {
        format!("ConstantScore(FieldExistsQuery [field={field}])")
    } else {
        format!("ConstantScore(_field_names:{field})")
    }
}

/// A `dis_max` query's.
fn best(mappings: &Mappings, queries: &[Query], tie_breaker: f32) -> String {
    let queries = queries.iter();
    let shown: Vec<String> = queries.map(|query| describe(query, mappings)).collect();
    let tie = if tie_breaker == 0.0 {
        String::new()
    } else {
        format!("~{}", java_float(tie_breaker))
    };
    format!("({}){tie}", shown.join(" | "))
}

/// The terms of a `terms` query, each once and in order.
fn terms(mappings: &Mappings, field: &str, values: &[Value]) -> String {
    let values = values.iter();
    let listed: BTreeSet<String> = values
        .map(|value| mappings.normalize(field, text(value)))
        .collect();
    let listed: Vec<String> = listed.into_iter().collect();
    format!("{field}:({})", listed.join(" "))
}

fn near(mappings: &Mappings, query: &Fuzzy) -> String {
    let edits = query.options.fuzziness.distance(&query.value);
    let fields = query.fields.iter();
    let shown: Vec<String> = fields
        .map(|(field, _)| format!("{field}:{}~{edits}", query.value_on(mappings, field)))
        .collect();
    shown.join(" | ")
}

/// `query` with its boost, as Lucene's `BoostQuery` shows it: `(query)^2.0`.
pub(super) fn boosted(query: String, boost: f32) -> String {
    if (boost - 1.0).abs() < f32::EPSILON {
        query
    } else {
        format!("({query})^{}", java_float(boost))
    }
}

/// Java's `Float.toString` for the boosts people write: `2.0`, `0.5`.
#[must_use]
pub fn java_float(value: f32) -> String {
    if value.fract() == 0.0 && value.abs() < 1e7 {
        format!("{value:.1}")
    } else {
        value.to_string()
    }
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn term(mappings: &Mappings, field: &str, value: &Value) -> String {
    let of_field = mappings.boost(field);
    if let Some(shown) = ranges::term(mappings, field, value) {
        return boosted(shown, of_field);
    }
    let value = text(value);
    let shown = match fields::lookup(mappings, field) {
        Some(FieldType::Text(text)) => {
            let shown = boosted(format!("{field}:{value}"), of_field);
            return if text.match_only {
                format!("ConstantScore({shown})")
            } else {
                shown
            };
        }
        Some(kind) if range::integer_bounds(kind).is_some() => range::points(field, &value, &value),
        _ if mappings.is_joined(field) => format!("{field}:{value}"),
        _ => format!(
            "ConstantScore({field}:{})",
            mappings.normalize(field, value)
        ),
    };
    boosted(shown, of_field)
}

/// Lucene's `BooleanQuery`: `must` as `+`, `must_not` as `-`, `should` bare and `filter` as `#`, in OpenSearch's
/// order, a nested one in parentheses, and `~n` for `minimum_should_match`.
fn boolean(mappings: &Mappings, query: &Bool) -> String {
    let mut clauses = Vec::new();
    let groups: [(&str, &[Query]); 4] = [
        ("+", &query.must),
        ("-", &query.must_not),
        ("", &query.should),
        ("#", &query.filter),
    ];
    for (prefix, group) in groups {
        for clause in group {
            let shown = describe(clause, mappings);
            let shown = if is_boolean(clause, mappings) {
                format!("({shown})")
            } else {
                shown
            };
            clauses.push(format!("{prefix}{shown}"));
        }
    }
    let mut shown = clauses.join(" ");
    if let Some(minimum) = query
        .minimum_should_match
        .as_deref()
        .and_then(|minimum| minimum.parse::<i64>().ok())
        .filter(|&minimum| minimum > 0)
    {
        shown = format!("({shown})~{minimum}");
    }
    boosted(shown, query.boost)
}

/// Whether Lucene builds `query` as a `BooleanQuery` without a boost, which a `BooleanQuery` around it shows in
/// parentheses.
fn is_boolean(query: &Query, mappings: &Mappings) -> bool {
    let unboosted = |boost: f32| (boost - 1.0).abs() < f32::EPSILON;
    match query {
        Query::Bool(query) => unboosted(query.boost),
        Query::Match(query) => {
            if let Some(words) = by_word(mappings, query) {
                return is_boolean(&words, mappings);
            }
            unboosted(query.boost)
                && tokens(
                    mappings,
                    &query.field,
                    query.analyzer.as_deref(),
                    &text(&query.query),
                    Seeks::Words,
                )
                .is_some_and(|words| words.len() > 1)
        }
        Query::MatchPhrase(query) => {
            by_word::phrase(mappings, query).is_some_and(|query| is_boolean(&query, mappings))
        }
        Query::PhrasePrefix(query) => by_word::phrase_prefix(mappings, query)
            .is_some_and(|query| is_boolean(&query, mappings)),
        _ => false,
    }
}

/// The tokens `text` makes with `field`'s search analyzer, or `analyzer`.
fn tokens(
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

fn matched(mappings: &Mappings, query: &Match) -> String {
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
                .and_then(|minimum| minimum.parse::<i64>().ok())
                .filter(|&minimum| minimum > 0)
            {
                Some(minimum) => format!("({joined})~{minimum}"),
                None => joined,
            }
        }
    };
    boosted(shown, query.boost)
}

fn phrase(mappings: &Mappings, query: &MatchPhrase) -> String {
    let field = &query.field;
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
            constant(mappings, field, places::phrase(field, &places, query.slop))
        }
    };
    boosted(shown, query.boost)
}

fn phrase_prefix(mappings: &Mappings, query: &PhrasePrefix) -> String {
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

/// `shown`, whose score does not depend on what it finds in a `match_only_text` field.
fn constant(mappings: &Mappings, field: &str, shown: String) -> String {
    if fields::is_match_only(mappings, field) {
        format!("ConstantScore({shown})")
    } else {
        shown
    }
}

/// As Lucene shows a `CoveringQuery`, whose terms it sorts.
fn covering(mappings: &Mappings, query: &TermsSet) -> String {
    if query.values.is_empty() {
        return "MatchNoDocsQuery(\"No terms supplied for \"terms_set\" query.\")".to_owned();
    }
    let plain = TermsSet {
        boost: 1.0,
        ..query.clone()
    };
    let mut terms: Vec<String> = plain
        .terms()
        .map(|term| describe(&term, mappings))
        .collect();
    terms.sort_unstable();
    let needed = match &query.needed {
        Needed::Field(field) => format!("long({field})"),
        Needed::Script(script) => {
            let mut script = script.script.clone();
            script.params.remove(NUM_TERMS);
            format!("script({script})")
        }
        Needed::Unsaid => String::new(),
    };
    let terms = terms.join(", ");
    boosted(
        format!("CoveringQuery(queries=[{terms}], minimumNumberMatch={needed})"),
        query.boost,
    )
}

/// A text query without words, which finds nothing or, with `zero_terms_query: all`, everything.
fn wordless(finds_all: bool, boost: f32) -> String {
    if finds_all {
        boosted("*:*".to_owned(), boost)
    } else {
        "MatchNoDocsQuery(\"Matching no documents because no terms present\")".to_owned()
    }
}

fn pattern(mappings: &Mappings, query: &TermPattern) -> String {
    if let Some(start) = runs::starting(mappings, query) {
        return describe(&start, mappings);
    }
    let query = normalized::pattern(mappings, query);
    let shown = match query.kind {
        Kind::Prefix => format!("{}:{}*", query.field, query.value),
        Kind::Term | Kind::Wildcard => format!("{}:{}", query.field, query.value),
        Kind::Regexp(_) => format!("{}:/{}/", query.field, query.value),
    };
    boosted(shown, query.boost)
}

#[cfg(test)]
mod tests;
