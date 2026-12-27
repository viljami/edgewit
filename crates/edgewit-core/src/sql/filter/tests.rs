use rstest::rstest;
use serde_json::{Value, json};

use super::{Filter, filter};
use crate::{
    mapping::Mappings,
    ppl::{command::Command, parser::parse},
    sql::{
        SqlError,
        expression::{Context, Dialect, Expr},
        parser::select_of,
    },
};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "b": {"type": "boolean"},
        "ts": {"type": "date"},
        "nanos": {"type": "date_nanos"},
        "t": {"type": "text"},
        "s": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap_or_default()
}

fn split(condition: Option<&Expr>, dialect: Dialect) -> Result<Filter, SqlError> {
    let context = Context {
        dialect,
        now: jiff::civil::date(2026, 12, 24).at(12, 23, 29, 0),
    };
    filter(condition, &mappings(), &context)
}

fn sql(condition: &str) -> Result<Filter, SqlError> {
    let select = select_of(&format!("SELECT * FROM a WHERE {condition}"));
    split(select.filter.as_ref(), Dialect::Sql)
}

fn ppl(condition: &str) -> Result<Filter, SqlError> {
    let mut query = parse(&format!("source=a | where {condition}"))?;
    let Some(Command::Where(condition)) = query.commands.pop() else {
        panic!("not a where: {condition}");
    };
    split(Some(&condition), Dialect::Ppl)
}

/// The query, when it is all there is to the condition.
fn whole(filter: Result<Filter, SqlError>) -> Value {
    let filter = filter.unwrap_or_else(|error| panic!("{error:?}"));
    assert_eq!(filter.rest, vec![]);
    filter.query
}

#[rstest]
#[case::equal("k = 'a'", json!({"term": {"k": "a"}}))]
#[case::text_with_keyword("s = 'a'", json!({"term": {"s.raw": "a"}}))]
#[case::text_by_its_words("t = 'a'", json!({"term": {"t": "a"}}))]
#[case::not_equal("n != 5", json!({"bool": {"filter": [{"exists": {"field": "n"}}], "must_not": [{"term": {"n": 5}}]}}))]
#[case::greater("n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::greater_or_equal("n >= 5", json!({"range": {"n": {"gte": 5}}}))]
#[case::less("n < 5", json!({"range": {"n": {"lt": 5}}}))]
#[case::less_or_equal("n <= 5", json!({"range": {"n": {"lte": 5}}}))]
#[case::the_field_last("5 < n", json!({"range": {"n": {"gt": 5}}}))]
#[case::a_computed_constant("n > abs(-3) + 2", json!({"range": {"n": {"gt": 5}}}))]
#[case::between("n BETWEEN 1 AND 2", json!({"range": {"n": {"gte": 1, "lte": 2}}}))]
#[case::in_list("k IN ('a', upper('b'))", json!({"terms": {"k": ["a", "B"]}}))]
#[case::not_in("k NOT IN ('a')", json!({"bool": {"must_not": [{"terms": {"k": ["a"]}}]}}))]
#[case::like("k LIKE 'a%b_\\%'", json!({"wildcard": {"k": {"value": "a*b?%", "case_insensitive": true}}}))]
#[case::like_of_a_text("s LIKE 'a b%'", json!({"wildcard": {"s.raw": {"value": "a b*", "case_insensitive": true}}}))]
#[case::null("k IS NULL", json!({"bool": {"must_not": [{"exists": {"field": "k"}}]}}))]
#[case::null_as_a_function("isnull(k)", json!({"bool": {"must_not": [{"exists": {"field": "k"}}]}}))]
#[case::not_null_as_a_function("isnotnull(k)", json!({"exists": {"field": "k"}}))]
#[case::a_boolean("b", json!({"term": {"b": true}}))]
#[case::a_chain_of_or("n = 1 OR n = 2 OR b", json!({"bool": {"should": [
    {"term": {"n": 1}}, {"term": {"n": 2}}, {"term": {"b": true}},
], "minimum_should_match": 1}}))]
#[case::a_chain_of_and("n = 1 AND k = 'a' AND b", json!({"bool": {"filter": [
    {"term": {"n": 1}}, {"term": {"k": "a"}}, {"term": {"b": true}},
]}}))]
#[case::and_in_or("b OR n = 1 AND k = 'a'", json!({"bool": {"should": [
    {"term": {"b": true}}, {"bool": {"filter": [{"term": {"n": 1}}, {"term": {"k": "a"}}]}},
], "minimum_should_match": 1}}))]
#[case::not("NOT n > 5", json!({"bool": {"must_not": [{"range": {"n": {"gt": 5}}}]}}))]
fn what_the_index_has_becomes_a_query(#[case] condition: &str, #[case] expected: Value) {
    assert_eq!(whole(sql(condition)), expected);
}

fn instants(field: &str, mut bounds: Value) -> Value {
    bounds["format"] = json!("strict_date_optional_time_nanos");
    json!({"range": {field: bounds}})
}

/// A day is its midnight and not the whole day, as OpenSearch has it.
#[rstest]
#[case::a_day("ts <= '2024-01-31'", instants("ts", json!({"lte": "2024-01-31T00:00:00"})))]
#[case::a_time("ts > '2024-01-31 10:15:30'", instants("ts", json!({"gt": "2024-01-31T10:15:30"})))]
#[case::nanoseconds("nanos > '2024-01-31 10:15:30.123456789'", instants("nanos", json!({"gt": "2024-01-31T10:15:30.123456789"})))]
#[case::a_day_as_such("ts > DATE '2024-01-31'", instants("ts", json!({"gt": "2024-01-31"})))]
#[case::a_computed_time(
    "ts >= date_sub(now(), INTERVAL 1 DAY)",
    instants("ts", json!({"gte": "2026-12-23T12:23:29"}))
)]
#[case::equal("ts = '2024-01-31'", instants("ts", json!({"gte": "2024-01-31T00:00:00", "lte": "2024-01-31T00:00:00"})))]
#[case::between(
    "ts BETWEEN '2024-01-01' AND '2024-01-31'",
    instants("ts", json!({"gte": "2024-01-01T00:00:00", "lte": "2024-01-31T00:00:00"}))
)]
#[case::in_list("ts IN ('2024-01-31')", json!({"bool": {"should": [
    instants("ts", json!({"gte": "2024-01-31T00:00:00", "lte": "2024-01-31T00:00:00"})),
], "minimum_should_match": 1}}))]
#[case::by_the_format_of_the_field("ts > '2024'", json!({"range": {"ts": {"gt": "2024"}}}))]
fn a_date_field_compares_with_instants(#[case] condition: &str, #[case] expected: Value) {
    assert_eq!(whole(sql(condition)), expected);
}

/// `NOT NULL` is `NULL` in PPL, so a document without the field meets neither a condition nor its opposite.
#[rstest]
#[case::a_comparison("not n > 5", json!({"bool": {
    "filter": [{"exists": {"field": "n"}}], "must_not": [{"range": {"n": {"gt": 5}}}],
}}))]
#[case::a_null("not isnull(n)", json!({"bool": {"must_not": [{"bool": {"must_not": [{"exists": {"field": "n"}}]}}]}}))]
#[case::twice("not not b", json!({"term": {"b": true}}))]
#[case::or("not (b or n = 1)", json!({"bool": {"filter": [
    {"bool": {"filter": [{"exists": {"field": "b"}}], "must_not": [{"term": {"b": true}}]}},
    {"bool": {"filter": [{"exists": {"field": "n"}}], "must_not": [{"term": {"n": 1}}]}},
]}}))]
#[case::and("not (b and n = 1)", json!({"bool": {"should": [
    {"bool": {"filter": [{"exists": {"field": "b"}}], "must_not": [{"term": {"b": true}}]}},
    {"bool": {"filter": [{"exists": {"field": "n"}}], "must_not": [{"term": {"n": 1}}]}},
], "minimum_should_match": 1}}))]
fn not_of_a_missing_field_is_null_in_ppl(#[case] condition: &str, #[case] expected: Value) {
    assert_eq!(whole(ppl(condition)), expected);
}

/// Everything an index cannot tell is computed on the hits, and the parts beside it still narrow the search.
#[rstest]
#[case::of_a_function(sql("n > 1 AND abs(n) = 2 AND k = 'a'"), json!({"bool": {"filter": [
    {"range": {"n": {"gt": 1}}}, {"term": {"k": "a"}},
]}}))]
#[case::one_query_left(sql("n > 1 AND abs(n) = 2"), json!({"range": {"n": {"gt": 1}}}))]
#[case::in_an_or(sql("n > 1 OR abs(n) = 2"), json!({"match_all": {}}))]
#[case::in_a_not(sql("NOT abs(n) = 2"), json!({"match_all": {}}))]
#[case::two_fields(sql("k = k"), json!({"match_all": {}}))]
#[case::between_fields(sql("5 BETWEEN n AND 7"), json!({"match_all": {}}))]
#[case::up_to_a_field(sql("n BETWEEN 1 AND n + 1"), json!({"match_all": {}}))]
#[case::a_list_with_a_field(sql("n IN (1, n + 1)"), json!({"match_all": {}}))]
#[case::null(sql("n = NULL"), json!({"match_all": {}}))]
#[case::null_of_a_function(sql("upper(k) IS NULL"), json!({"match_all": {}}))]
#[case::a_pattern_with_a_field(sql("k LIKE k"), json!({"match_all": {}}))]
#[case::a_text_like_a_pattern(sql("t LIKE 'a b%'"), json!({"match_all": {}}))]
#[case::a_text_in_ppl(ppl("t = 'a b'"), json!({"match_all": {}}))]
#[case::a_text_in_a_list_in_ppl(ppl("t in ('a b')"), json!({"match_all": {}}))]
#[case::more_than_a_long(sql("n < 10000000000000000000"), json!({"match_all": {}}))]
#[case::more_than_a_long_in_a_list(sql("n IN (1, 10000000000000000000)"), json!({"match_all": {}}))]
#[case::a_constant(sql("1 = 1"), json!({"match_all": {}}))]
fn what_the_index_does_not_have_is_computed(
    #[case] found: Result<Filter, SqlError>,
    #[case] query: Value,
) {
    let found = found.unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!((found.query, found.rest.len()), (query, 1));
}

#[test]
fn no_condition_matches_every_document() {
    assert_eq!(
        split(None, Dialect::Sql),
        Ok(Filter {
            query: json!({"match_all": {}}),
            rest: vec![]
        })
    );
}

#[rstest]
#[case::compared("zz = 1")]
#[case::null("zz IS NULL")]
#[case::in_a_list("zz IN (1)")]
#[case::in_a_function("abs(zz) = 1")]
fn an_unknown_field_is_refused(#[case] condition: &str) {
    assert_eq!(sql(condition), Err(SqlError::unknown_field("zz")));
}

/// Each date is a clause of its own, and a query takes only so many.
#[test]
fn many_dates_are_compared_on_the_rows() {
    let of = |count: usize| {
        sql(&format!(
            "ts IN ({})",
            vec!["'2024-01-31'"; count].join(", ")
        ))
    };
    assert_eq!(of(500).map(|filter| filter.rest.len()), Ok(0));
    assert_eq!(of(501).map(|filter| filter.rest.len()), Ok(1));
}

/// PPL orders by the scores of its full-text functions, where a part without one gives 1.
#[rstest]
#[case::alone(whole(ppl("match(t, 'a')")), json!({"match": {"t": {"query": "a"}}}))]
#[case::in_sql(whole(sql("match(t, 'a') AND n = 1")), json!({"bool": {"filter": [{"match": {"t": {"query": "a"}}}, {"term": {"n": 1}}]}}))]
#[case::in_ppl(whole(ppl("match(t, 'a') and n = 1")), json!({"bool": {"must": [{"match": {"t": {"query": "a"}}}, {"constant_score": {"filter": {"term": {"n": 1}}}}]}}))]
#[case::either(whole(ppl("match(t, 'a') or n = 1")), json!({"bool": {"should": [{"match": {"t": {"query": "a"}}}, {"constant_score": {"filter": {"term": {"n": 1}}}}], "minimum_should_match": 1}}))]
#[case::both_within(whole(ppl("(match(t, 'a') and n = 1) or b")), json!({"bool": {"should": [
    {"bool": {"must": [{"match": {"t": {"query": "a"}}}, {"constant_score": {"filter": {"term": {"n": 1}}}}]}},
    {"constant_score": {"filter": {"term": {"b": true}}}},
], "minimum_should_match": 1}}))]
#[case::without(whole(ppl("n = 1 and b")), json!({"bool": {"filter": [{"term": {"n": 1}}, {"term": {"b": true}}]}}))]
#[case::negated_in_ppl(whole(ppl("not match(t, 'a')")), json!({"bool": {"must_not": [{"match": {"t": {"query": "a"}}}]}}))]
fn a_full_text_function_is_a_query(#[case] found: Value, #[case] expected: Value) {
    assert_eq!(found, expected);
}

#[test]
fn a_full_text_function_needs_a_field_of_the_index() {
    assert_eq!(sql("match(zz, 'a')"), Err(SqlError::unknown_field("zz")));
}

/// Beside a computed condition, a hit tells whether the function finds it.
#[rstest]
#[case::sql(sql("n = 1 AND (match(t, 'a') OR n + 1 > 2)"), "filter", json!({"term": {"n": 1}}))]
#[case::ppl(ppl("n = 1 and (match(t, 'a') or n + 1 > 2)"), "must", json!({"constant_score": {"filter": {"term": {"n": 1}}}}))]
fn a_hit_tells_what_finds_it(
    #[case] found: Result<Filter, SqlError>,
    #[case] clause: &str,
    #[case] kept: Value,
) {
    let filter = found.unwrap_or_else(|error| panic!("{error:?}"));
    let name = r#"full text match(t, "a")"#;
    let told = json!({"bool": {"must": [{"match": {"t": {"query": "a"}}}], "_name": name}});

    assert_eq!(
        filter.query,
        json!({"bool": {clause: [kept], "should": [told]}})
    );
    let context = Context::new(Dialect::Sql);
    let met = [
        json!({"n": 0}),
        json!({"n": 0, name: true}),
        json!({"n": 5}),
    ]
    .map(|source| filter.rest[0].is_met(&source, &context));
    assert_eq!(met, [Ok(false), Ok(true), Ok(true)]);
}

#[test]
fn a_score_is_compared_on_the_hits() {
    let filter = sql("_score > 0.5").unwrap_or_else(|error| panic!("{error:?}"));
    let context = Context::new(Dialect::Sql);
    let met = [json!({"_score": 0.7}), json!({"_score": 0.2}), json!({})]
        .map(|source| filter.rest[0].is_met(&source, &context));

    assert_eq!(met, [Ok(true), Ok(false), Ok(false)]);
}
