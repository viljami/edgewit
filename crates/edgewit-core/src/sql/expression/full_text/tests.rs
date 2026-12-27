use rstest::rstest;
use serde_json::{Value, json};

use super::{FullText, Function, is_option, is_score};
use crate::{
    ppl,
    sql::{SqlError, expression::Expr, parser::select_of},
};

/// The first full-text function in the condition `condition` of SQL.
fn call(condition: &str) -> FullText {
    let select = select_of(&format!("SELECT * FROM a WHERE {condition}"));
    let filter = select.filter.unwrap_or(Expr::Literal(Value::Null));
    let mut found = Vec::new();
    filter.full_texts(&mut found);
    found[0].clone()
}

#[rstest]
#[case::one("match(t, 'a')", json!({"match": {"t": {"query": "a"}}}))]
#[case::other_name("matchquery(t, 'a')", json!({"match": {"t": {"query": "a"}}}))]
#[case::phrase("matchphrase(t, 'a b', slop=2)", json!({"match_phrase": {"t": {"query": "a b", "slop": 2}}}))]
#[case::phrase_prefix("match_phrase_prefix(t, 'a b', max_expansions='9')", json!({"match_phrase_prefix": {"t": {"query": "a b", "max_expansions": 9}}}))]
#[case::bool_prefix("match_bool_prefix(t, 'a')", json!({"match_bool_prefix": {"t": {"query": "a"}}}))]
#[case::several("multi_match([t, 'u' ^ 2, v 1.5], 'a', type='PHRASE')", json!({"multi_match": {"query": "a", "fields": ["t", "u^2", "v^1.5"], "type": "phrase"}}))]
#[case::every_field("multimatch([], 'a')", json!({"multi_match": {"query": "a"}}))]
#[case::named("multimatchquery(query='a', fields='t, u', operator='or')", json!({"multi_match": {"query": "a", "fields": ["t", "u"], "operator": "OR"}}))]
#[case::simple("simple_query_string(['*'], 'a', flags='or|and')", json!({"simple_query_string": {"query": "a", "fields": ["*"], "flags": "OR|AND"}}))]
#[case::query_string("query_string([t], 'a', time_zone='+02:00', tie_breaker=0.3)", json!({"query_string": {"query": "a", "fields": ["t"], "time_zone": "+02:00", "tie_breaker": 0.3}}))]
#[case::star_without_quotes("query_string([*], 'a')", json!({"query_string": {"query": "a", "fields": ["*"]}}))]
#[case::query("query('t:a', escape='TRUE')", json!({"query_string": {"query": "t:a", "escape": true}}))]
#[case::wildcard(r"wildcard_query(t, 'a%b_c*\%\_', case_insensitive=false)", json!({"wildcard": {"t": {"value": "a*b?c*%_", "case_insensitive": false}}}))]
#[case::after_a_field("t = match_phrase('a b')", json!({"match_phrase": {"t": {"query": "a b"}}}))]
#[case::several_after_a_field("t = multi_match('a')", json!({"multi_match": {"query": "a", "fields": ["t"]}}))]
#[case::fuzzy("match(t, 'a', fuzziness='auto', fuzzy_rewrite='top_terms_boost_3', lenient=true)", json!({"match": {"t": {"query": "a", "fuzziness": "AUTO", "fuzzy_rewrite": "top_terms_boost_3", "lenient": true}}}))]
#[case::no_words("match(t, 'a', zero_terms_query='ALL')", json!({"match": {"t": {"query": "a", "zero_terms_query": "all"}}}))]
#[case::no_words_null("match(t, 'a', zero_terms_query='null')", json!({"match": {"t": {"query": "a", "zero_terms_query": "none"}}}))]
#[case::weighted("score(match(t, 'a'), 2)", json!({"match": {"t": {"query": "a", "boost": 2.0}}}))]
#[case::weighted_twice("score_query(match(t, 'a', boost=3), 2)", json!({"match": {"t": {"query": "a", "boost": 6.0}}}))]
#[case::unweighted("scorequery(match(t, 'a'))", json!({"match": {"t": {"query": "a", "boost": 1.0}}}))]
fn a_function_is_the_query_of_its_name(#[case] condition: &str, #[case] query: Value) {
    assert_eq!(call(condition).query(), Ok(query));
}

#[rstest]
#[case::operator(
    "match(t, 'a', operator='xor')",
    "Invalid operator value: 'xor'. Available values are: OR, AND."
)]
#[case::whole(
    "match(t, 'a', prefix_length=1.5)",
    "Invalid prefix_length value: '1.5'. Accepts only integer values."
)]
#[case::boost(
    "match(t, 'a', boost='x')",
    "Invalid boost value: 'x'. Accepts only floating point values greater than 0."
)]
#[case::tie_breaker(
    "multi_match([t], 'a', tie_breaker='x')",
    "Invalid tie_breaker value: 'x'. Accepts only floating point values in range 0 to 1."
)]
#[case::float(
    "multi_match([t], 'a', cutoff_frequency='x')",
    "Invalid cutoff_frequency value: 'x'. Accepts only floating point values."
)]
#[case::flag(
    "match(t, 'a', lenient='yes')",
    "Invalid lenient value: 'yes'. Accepts only boolean values: 'true' or 'false'."
)]
#[case::no_words(
    "match(t, 'a', zero_terms_query='some')",
    "Invalid zero_terms_query value: 'some'. Available values are: NONE, ALL, NULL."
)]
#[case::rewrite(
    "match(t, 'a', fuzzy_rewrite='top_terms_x')",
    "Invalid fuzzy_rewrite value: 'top_terms_x'. Available values are: constant_score, scoring_boolean, constant_score_boolean, top_terms_X, top_terms_boost_X, top_terms_blended_freqs_X, where X is an integer value."
)]
#[case::zone(
    "query_string([t], 'a', time_zone='x/y')",
    "Invalid time_zone value: 'x/y'. For more information, follow this link: https://docs.oracle.com/javase/8/docs/api/java/time/ZoneId.html#of-java.lang.String-"
)]
#[case::flags(
    "simple_query_string([t], 'a', flags='OR|X')",
    "Invalid flags value: 'OR|X'. Available values are: ALL, NONE, AND, NOT, OR, PREFIX, PHRASE, PRECEDENCE, ESCAPE, WHITESPACE, FUZZY, NEAR, SLOP and any combinations of these separated by '|'."
)]
fn a_value_that_a_parameter_does_not_take_is_named(#[case] condition: &str, #[case] details: &str) {
    let expected = SqlError::internal("RuntimeException", details.to_owned());

    assert_eq!(call(condition).query(), Err(expected));
}

#[rstest]
#[case::twice(
    "match(t, 'a', slop=1, slop=2)",
    "Parameter 'slop' can only be specified once."
)]
#[case::of_another(
    "match_phrase(t, 'a', operator='and')",
    "Parameter operator is invalid for match_phrase function."
)]
#[case::of_wildcard(
    "wildcard_query(t, 'a', slop=1)",
    "Parameter slop is invalid for wildcard function."
)]
#[case::of_query(
    "query('a', default_field='t')",
    "Parameter default_field is invalid for query function."
)]
fn a_parameter_that_does_not_belong_is_named(#[case] condition: &str, #[case] details: &str) {
    assert_eq!(call(condition).query(), Err(SqlError::semantic(details)));
}

#[test]
fn a_computed_value_is_not_searched() {
    let mut computed = call("match(t, 'a')");
    computed.field = Some(Expr::Literal("t".into()));

    let error = SqlError::unsupported("[match] of a computed value");
    assert_eq!(computed.query(), Err(error));
}

/// PPL has fewer names than SQL.
#[rstest]
#[case::both(
    "match_bool_prefix",
    Some(Function::MatchBoolPrefix),
    Some(Function::MatchBoolPrefix)
)]
#[case::simple(
    "simple_query_string",
    Some(Function::SimpleQueryString),
    Some(Function::SimpleQueryString)
)]
#[case::sql_only("query", Some(Function::Query), None)]
#[case::old_name("matchphrasequery", Some(Function::MatchPhrase), None)]
#[case::other("upper", None, None)]
fn each_language_has_its_names(
    #[case] name: &str,
    #[case] sql: Option<Function>,
    #[case] ppl: Option<Function>,
) {
    assert_eq!((Function::of_sql(name), Function::of_ppl(name)), (sql, ppl));
}

#[test]
fn options_and_scores_are_known_by_name() {
    let names = [
        "slop",
        "cutoff_frequency",
        "flags",
        "default_field",
        "case_insensitive",
        "nope",
    ];
    assert_eq!(names.map(is_option), [true, true, true, true, true, false]);
    assert_eq!(
        ["score", "scorequery", "scores"].map(is_score),
        [true, true, false]
    );
}

/// Where no search answers it, each language has an error of its own.
#[test]
fn a_function_out_of_place_is_refused() {
    let rows = ppl::parser::parse("source=a | head 1 | where match(t, 'a')")
        .and_then(|query| ppl::plan::plan(&query))
        .map(|plan| plan.rest.len());
    let error = |dialect| {
        let error = call("match(t, 'a')").misplaced(dialect);
        (error.status, error.kind, error.reason, error.details)
    };

    assert_eq!(rows, Ok(1));
    assert_eq!(
        error(super::Dialect::Sql),
        (
            500,
            "UnsupportedOperationException".to_owned(),
            "There was internal problem at backend".to_owned(),
            "OpenSearch defined function [match] is only supported in WHERE and HAVING clause."
                .to_owned(),
        )
    );
    assert_eq!(
        error(super::Dialect::Ppl),
        (
            500,
            "SQLException".to_owned(),
            "Failed to prepare the query plan for execution.".to_owned(),
            "Relevance search query functions are only supported when they are pushed down"
                .to_owned(),
        )
    );
}
