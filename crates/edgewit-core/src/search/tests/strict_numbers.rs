//! Numbers and `minimum_should_match` that OpenSearch refuses. The compat tests hold the same queries against it.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open};
use crate::{
    mapping::{FieldType, Mappings},
    search::compile::is_in_range,
};

#[fixture]
#[once]
fn items() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text"},
        "n": {"type": "integer"},
        "b": {"type": "byte"},
        "l": {"type": "long"},
        "x": {"type": "double"},
    }}))
    .unwrap();
    let analyzers = meta.mappings.analyzers.clone();
    meta.mappings.bind(&analyzers).unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    items.put(
        "0",
        &json!({"t": "a b c", "n": i32::MAX, "b": 1, "l": i64::MAX, "x": 1}),
    );
    items.put(
        "1",
        &json!({"t": "a", "n": i32::MIN, "b": -1, "l": i64::MIN, "x": 2}),
    );
    items.engine.refresh("items").unwrap();
    items
}

/// The ids that `query` finds, or why it is refused.
fn found(items: &Items, query: &Value) -> Result<String, String> {
    let found = items.search(&json!({"query": query}));
    let found = found.map_err(|error| error.detail.unwrap().cause.unwrap().reason)?;
    let ids = found.hits.iter().map(|hit| hit["_id"].as_str().unwrap());
    let mut ids: Vec<&str> = ids.collect();
    ids.sort_unstable();
    Ok(ids.join(" "))
}

#[rstest]
#[case::most_of_an_integer(json!({"term": {"n": 2_147_483_647}}), "0")]
#[case::least_of_an_integer(json!({"term": {"n": "-2147483648"}}), "1")]
#[case::more_than_a_byte(json!({"term": {"b": 300}}), "")]
#[case::most_of_a_long(json!({"term": {"l": i64::MAX}}), "0")]
#[case::least_of_a_long(json!({"term": {"l": "-9223372036854775808"}}), "1")]
#[case::exponent_of_a_long(json!({"range": {"l": {"gt": "1e3"}}}), "0")]
#[case::most_of_a_double(json!({"range": {"x": {"lt": 1e300}}}), "0 1")]
fn numbers_that_fit(items: &Items, #[case] query: Value, #[case] ids: &str) {
    assert_eq!(found(items, &query).as_deref(), Ok(ids));
}

#[rstest]
#[case::integer(json!({"term": {"n": 2_147_483_648_i64}}), "Value [2147483648] is out of range for an integer")]
#[case::below_an_integer(json!({"range": {"n": {"gte": -2_147_483_649_i64}}}), "Value [-2147483649] is out of range for an integer")]
#[case::byte(json!({"terms": {"b": [1, 1e10]}}), "Value [1.0E10] is out of range for an integer")]
#[case::text(json!({"term": {"n": "3000000000"}}), "Value [[33 30 30 30 30 30 30 30 30 30]] is out of range for an integer")]
#[case::long(json!({"term": {"l": 9_223_372_036_854_775_808_u64}}), "Value [9223372036854775808] is out of range for a long")]
#[case::below_a_long(json!({"term": {"l": -1e19}}), "Value [-1.0E19] is out of range for a long")]
#[case::text_on_a_long(json!({"term": {"l": "9223372036854775808"}}), "Value [9223372036854775808] is out of range for a long")]
#[case::match_on_an_integer(json!({"match": {"n": 3_000_000_000_i64}}), "Value [[33 30 30 30 30 30 30 30 30 30]] is out of range for an integer")]
#[case::letter_on_a_long(json!({"term": {"l": "1d"}}), "For input string: \"1d\"")]
#[case::blank_on_a_long(json!({"term": {"l": " 1"}}), "For input string: \" 1\"")]
fn numbers_that_do_not(items: &Items, #[case] query: Value, #[case] why: &str) {
    assert_eq!(
        found(items, &query),
        Err(format!("failed to create query: {why}"))
    );
}

#[rstest]
#[case::bool(json!({"bool": {"should": [{"match_all": {}}, {"match_all": {}}], "minimum_should_match": "x"}}))]
#[case::bool_of_one(json!({"bool": {"should": [{"match_all": {}}], "minimum_should_match": "x"}}))]
#[case::match_words(json!({"match": {"t": {"query": "a b", "minimum_should_match": "x"}}}))]
#[case::in_a_filter(json!({"bool": {"filter": {"match": {"t": {"query": "a b", "minimum_should_match": "x"}}}}}))]
#[case::inside_another(json!({"bool": {"should": [{"bool": {"should": [{"term": {"t": "a"}}, {"term": {"t": "b"}}], "minimum_should_match": "x"}}]}}))]
fn a_minimum_that_is_no_number(items: &Items, #[case] query: Value) {
    let why = "failed to create query: For input string: \"x\"";
    assert_eq!(found(items, &query), Err(why.to_owned()));
}

#[rstest]
#[case::one("1", "0 1")]
#[case::two("2", "0")]
#[case::condition("1<2", "0")]
fn a_minimum_that_is_one(items: &Items, #[case] least: &str, #[case] ids: &str) {
    let clauses = json!([{"term": {"t": "a"}}, {"term": {"t": "b"}}]);
    let query = json!({"bool": {"should": clauses, "minimum_should_match": least}});
    let nested = json!({"bool": {"should": [query]}});
    assert_eq!(found(items, &query).as_deref(), Ok(ids));
    assert_eq!(found(items, &nested).as_deref(), Ok(ids));
}

/// SQL compares such a number with each row.
#[rstest]
#[case::integer(FieldType::Integer, 2_147_483_647.0, 2_147_483_648.0)]
#[case::below_a_byte(FieldType::Byte, -2_147_483_648.0, -2_147_483_649.0)]
#[case::long(FieldType::Long, -9.223_372_036_854_775e18, 9.223_372_036_854_776e18)]
fn a_range_ends(#[case] field: FieldType, #[case] within: f64, #[case] beyond: f64) {
    let is_in = |number| is_in_range(&field, number);
    assert_eq!((is_in(within), is_in(beyond)), (true, false));
}

#[rstest]
#[case::without_optional_clauses(json!({"bool": {"must": {"match": {"t": "a"}}, "minimum_should_match": 1}}), "")]
#[case::beside_and(json!({"match": {"t": {"query": "a b", "operator": "and", "minimum_should_match": 1}}}), "")]
#[case::of_none_beside_and(json!({"match": {"t": {"query": "a b", "operator": "and", "minimum_should_match": 0}}}), "0")]
fn a_minimum_counts_optional_clauses(items: &Items, #[case] query: Value, #[case] ids: &str) {
    assert_eq!(found(items, &query).as_deref(), Ok(ids));
}
