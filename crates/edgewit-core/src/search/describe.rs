//! A query as Lucene's `Query.toString` shows it in OpenSearch 3, for `_validate/query`'s `explanation` and
//! `_explain`'s descriptions (ADR 0045): `t:quick`, `ConstantScore(k:a)`, `+a -b c #d`, `(x)^2.0`, and the
//! `IndexOrDocValuesQuery` and `ApproximateScoreQuery` that OpenSearch builds for numbers. Queries whose Lucene form
//! Edgewit does not reproduce are shown by their OpenSearch name and body fields instead.

use std::{borrow::Cow, collections::BTreeSet};

use serde_json::Value;

use super::{
    boosting::Boosting,
    by_word::{self, by_word},
    combined_fields, common_terms,
    compile::Context,
    covering::{Needed, TermsSet},
    fuzzy::Fuzzy,
    match_none::REASON,
    minimum::minimum_should_match,
    more_like_this, normalized,
    query::{Bool, Query},
    runs,
    slice::encode_id,
    term_pattern::{Kind, TermPattern},
};
use crate::{
    aggs::render::java_double,
    fields,
    mapping::{FieldType, Mappings, Seeks},
};

mod columns;
mod full_text;
mod multi;
pub mod places;
pub(super) mod points;
pub(super) mod presence;
mod range;
mod ranges;
mod version;

pub(super) use multi::only;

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

fn ranked(mappings: &Mappings, query: &super::function_score::FunctionScore) -> String {
    format!(
        "function score ({}, functions: [{}])",
        describe(&query.query, mappings),
        "{}".repeat(query.functions.len())
    )
}

/// `query` on an index with `mappings`, as Lucene shows it.
#[must_use]
pub fn describe(query: &Query, mappings: &Mappings) -> String {
    if let Some(shown) = super::derived::query::describe_one(query, mappings) {
        return shown;
    }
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
        } => boosted(terms(mappings, field, values), *boost),
        Query::InBitmap(query) => boosted(query.described(mappings), query.boost),
        Query::TermsSet(query) => covering(mappings, query),
        Query::Range(asked) if presence::is_unmapped(mappings, &asked.field) => presence::nothing(),
        Query::Range(asked) => {
            let asked = normalized::range(mappings, asked);
            let shown = version::range(mappings, &asked);
            let shown = shown.unwrap_or_else(|| range::range(mappings, &asked));
            boosted(shown, asked.boost)
        }
        Query::Showing(query) => describe(&query.term(), mappings),
        Query::Exists { field, boost } => boosted(presence::exists(mappings, field), *boost),
        Query::Ids { values, boost } => boosted(ids(values), *boost),
        Query::Bool(query) => boolean(mappings, query),
        Query::Match(query) => full_text::matched(mappings, query),
        Query::MatchPhrase(query) => match by_word::phrase(mappings, query) {
            Some(query) => describe(&query, mappings),
            None => full_text::phrase(mappings, query),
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
        Query::MatchNone | Query::Refused(_) => presence::nothing(),
        Query::Boosting(query) => boosted(boosting(mappings, query), query.boost),
        Query::FunctionScore(query) => boosted(ranked(mappings, query), query.boost),
        Query::CombinedFields(query) => combined_fields::shown(mappings, query),
        Query::CombinedWord(query) => combined_fields::shown_word(query),
        Query::CommonTerms(query) => common_terms::shown(mappings, query),
        Query::MoreLikeThis(query) => boosted(more_like_this::shown(query), query.boost),
        Query::Blended(query) => multi::blended(query),
        Query::Places(query) => boosted(
            constant(mappings, &query.field, places::query(query)),
            query.boost,
        ),
        Query::Spans(query) => boosted(places::span(&query.field, &query.span), query.boost),
        Query::Span(query) => boosted(
            super::span_query::shown::rule(mappings, &query.rule),
            query.boost,
        ),
        Query::Intervals(query) => super::intervals::describe(mappings, query)
            .map_or_else(presence::nothing, |shown| boosted(shown, query.boost)),
        Query::MultiMatch(query) => multi::shown(mappings, query),
        Query::QueryString(query) => format!("query_string({})", query.query),
        Query::PhrasePrefix(query) => full_text::phrase_prefix(mappings, query),
        Query::Nested(query) if fields::lookup(mappings, &query.path).is_none() => {
            "MatchNoDocsQuery(\"\")".to_owned()
        }
        Query::Nested(query) => boosted(
            format!(
                "ToParentBlockJoinQuery ({})",
                describe(&query.query, mappings)
            ),
            query.boost,
        ),
        // Lucene shows nothing for it.
        Query::Knn(query) => boosted(String::new(), query.boost),
        Query::Script(query) => query.describe(),
        Query::ScriptScore(query) => boosted(
            format!(
                "script_score ({}, {})",
                describe(&query.query, mappings),
                query.script.shown()
            ),
            query.boost,
        ),
        Query::Ltr(query) => super::ltr::describe(mappings, query),
        Query::RankFeature(query) => super::rank_feature::describe(mappings, query),
        Query::NeuralSparse(query) => super::neural_sparse::describe(mappings, query),
        Query::DistanceFeature(query) => super::distance_feature::describe(mappings, query),
        Query::Percolate(query) => super::percolate::describe(mappings, query),
        Query::Related(query) => super::related::describe::related(mappings, query),
        Query::ParentId(query) => super::related::describe::children(mappings, query),
        Query::Geo { field, .. } => format!("geo({field})"),
        Query::Shape(query) => boosted(format!("{}({})", query.name(), query.field), query.boost),
    }
}

fn boosting(mappings: &Mappings, query: &Boosting) -> String {
    format!(
        "FunctionScoreQuery({}, scored by boost(queryboost(score({}))^{}))",
        describe(&query.positive, mappings),
        describe(&query.negative, mappings),
        java_float(query.negative_boost)
    )
}

/// A `dis_max` query's.
fn best(mappings: &Mappings, queries: &[Query], tie_breaker: f32) -> String {
    let queries = queries.iter();
    let shown: Vec<String> = queries.map(|query| within(query, mappings)).collect();
    let tie = if tie_breaker == 0.0 {
        String::new()
    } else {
        format!("~{}", java_float(tie_breaker))
    };
    format!("({}){tie}", shown.join(" | "))
}

/// The documents with these ids, as OpenSearch codes them.
fn ids(ids: &[String]) -> String {
    let coded: BTreeSet<Vec<u8>> = ids.iter().map(|id| encode_id(id)).collect();
    if coded.is_empty() {
        return presence::nothing();
    }
    let shown: Vec<String> = coded.iter().map(|id| points::bytes(id)).collect();
    format!("_id:({})", shown.join(" "))
}

/// The terms of a `terms` query, each once and in order.
fn terms(mappings: &Mappings, field: &str, values: &[Value]) -> String {
    if values.is_empty() || presence::is_unmapped(mappings, field) {
        return presence::nothing();
    }
    if field == "_id" {
        let values: Vec<String> = values.iter().map(text).collect();
        return ids(&values);
    }
    if let Some(shown) =
        ranges::terms(mappings, field, values).or_else(|| points::terms(mappings, field, values))
    {
        return shown;
    }
    let values = values.iter();
    let listed: BTreeSet<String> = values
        .map(|value| mappings.normalize(field, text(value)))
        .collect();
    let listed: Vec<String> = listed.into_iter().collect();
    if let Some(shown) = version::terms(mappings, field, &listed.join(" ")) {
        return shown;
    }
    if mappings.is_wildcard(field) {
        return wild(field, &listed.join("|"));
    }
    format!("{field}:({})", listed.join(" "))
}

/// A query on a `wildcard` field.
fn wild(field: &str, pattern: &str) -> String {
    format!("WildcardMatchingQuery({field}:\"{pattern}\")")
}

fn near(mappings: &Mappings, query: &Fuzzy) -> String {
    let mut names = query.fields.iter().map(|(field, _)| field);
    if names.all(|field| presence::is_unmapped(mappings, field)) {
        return presence::nothing();
    }
    let edits = query.options.fuzziness.distance(&query.value);
    let fields = query.fields.iter();
    let shown: Vec<String> = fields
        .map(|(field, _)| format!("{field}:{}~{edits}", query.value_on(mappings, field)))
        .collect();
    shown.join(" | ")
}

/// `query` with its boost, as Lucene's `BoostQuery` shows it: `(query)^2.0`.
pub(super) fn boosted(query: String, boost: f32) -> String {
    // OpenSearch drops a query that finds nothing with its boost.
    if (boost - 1.0).abs() < f32::EPSILON || query == presence::nothing() {
        query
    } else {
        format!("({query})^{}", java_float(boost))
    }
}

/// Java's `Float.toString` for the boosts people write: `2.0`, `0.5`.
#[must_use]
pub fn java_float(value: f32) -> String {
    // The digits of the `float`, not those of the `double` that it is nearest to.
    java_double(value.to_string().parse().unwrap_or(f64::NAN))
}

fn text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn term(mappings: &Mappings, field: &str, value: &Value) -> String {
    if presence::is_unmapped(mappings, field) {
        return presence::nothing();
    }
    let of_field = mappings.boost(field);
    if let Some(shown) = ranges::term(mappings, field, value)
        .or_else(|| points::term(mappings, field, value))
        .or_else(|| version::term(mappings, field, value))
    {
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
        _ if field == "_id" => ids(&[value]),
        _ if mappings.is_wildcard(field) => wild(field, &mappings.normalize(field, value)),
        _ if !mappings.is_indexed(field) => {
            let bytes = points::bytes(mappings.normalize(field, value).as_bytes());
            format!("{field}:[{bytes} TO {bytes}]")
        }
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
    let nothing_asked = query.must.is_empty() && query.should.is_empty() && query.filter.is_empty();
    if nothing_asked && query.must_not.is_empty() {
        return boosted(MATCH_ALL.to_owned(), query.boost);
    }
    let mut clauses = Vec::new();
    let groups: [(&str, &[Query]); 4] = [
        ("+", &query.must),
        ("-", &query.must_not),
        ("", &query.should),
        ("#", &query.filter),
    ];
    for (prefix, group) in groups {
        for clause in group {
            clauses.push(format!("{prefix}{}", within(clause, mappings)));
        }
    }
    if nothing_asked {
        clauses.push("#*:*".to_owned());
    }
    let mut shown = clauses.join(" ");
    if let Some(minimum) = query
        .minimum_should_match
        .as_deref()
        .map(|minimum| minimum_should_match(minimum, query.should.len()))
        .filter(|&minimum| minimum > 0)
    {
        shown = format!("({shown})~{minimum}");
    }
    boosted(shown, query.boost)
}

/// `query` as another query around it shows it.
fn within(query: &Query, mappings: &Mappings) -> String {
    let shown = describe(query, mappings);
    if is_boolean(query, mappings) {
        format!("({shown})")
    } else {
        shown
    }
}

/// Whether Lucene builds `query` as a `BooleanQuery` without a boost, which a query around it shows in parentheses.
pub(super) fn is_boolean(query: &Query, mappings: &Mappings) -> bool {
    let unboosted = |boost: f32| (boost - 1.0).abs() < f32::EPSILON;
    match query {
        Query::Bool(query) => {
            let groups = [&query.must, &query.should, &query.filter, &query.must_not];
            unboosted(query.boost) && groups.iter().any(|group| !group.is_empty())
        }
        Query::MultiMatch(query) => {
            unboosted(query.boost)
                && multi::only(mappings, query).is_some_and(|query| is_boolean(&query, mappings))
        }
        Query::Match(query) => {
            if let Some(words) = by_word(mappings, query) {
                return is_boolean(&words, mappings);
            }
            unboosted(query.boost)
                && full_text::tokens(
                    mappings,
                    &query.field,
                    query.analyzer.as_deref(),
                    &text(&query.query),
                    Seeks::Words,
                )
                .is_some_and(|words| words.len() > 1)
        }
        Query::CombinedFields(query) => combined_fields::rewrite(mappings, query)
            .is_ok_and(|query| is_boolean(&query, mappings)),
        Query::MatchPhrase(query) => {
            by_word::phrase(mappings, query).is_some_and(|query| is_boolean(&query, mappings))
        }
        Query::PhrasePrefix(query) => by_word::phrase_prefix(mappings, query)
            .is_some_and(|query| is_boolean(&query, mappings)),
        _ => false,
    }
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
        Needed::Script(script) => format!("script({})", script.shown()),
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
    // As in OpenSearch, a `regexp` runs on a field that is not there.
    let is_regexp = matches!(query.kind, Kind::Regexp(_));
    if !is_regexp && presence::is_unmapped(mappings, &query.field) {
        return presence::nothing();
    }
    let query = normalized::pattern(mappings, query);
    if mappings.is_wildcard(&query.field) {
        let pattern = match query.kind {
            Kind::Prefix => format!("{}*", query.value),
            Kind::Term | Kind::Wildcard => query.value.clone(),
            Kind::Regexp(_) => format!("/{}/", query.value),
        };
        return boosted(wild(&query.field, &pattern), query.boost);
    }
    let shown = match query.kind {
        Kind::Prefix => format!("{}:{}*", query.field, query.value),
        Kind::Term | Kind::Wildcard => format!("{}:{}", query.field, query.value),
        Kind::Regexp(_) => format!("{}:/{}/", query.field, query.value),
    };
    boosted(shown, query.boost)
}

#[cfg(test)]
mod tests;
