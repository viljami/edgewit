use rstest::rstest;
use serde_json::{Value, json};

use super::body;
use crate::{mapping::Mappings, sql::parser::parse};

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "t": {"type": "text"},
        "s": {"type": "text", "fields": {"raw": {"type": "keyword"}}},
    }}))
    .unwrap_or_default()
}

fn query(condition: &str) -> Value {
    let select = parse(&format!("SELECT * FROM a WHERE {condition}"))
        .unwrap_or_else(|error| panic!("{error:?}"));
    body(&select, &mappings()).unwrap_or_else(|error| panic!("{error:?}"))["query"].clone()
}

#[rstest]
#[case::equal("k = 'a'", json!({"term": {"k": "a"}}))]
#[case::text_with_keyword("s = 'a'", json!({"term": {"s.raw": "a"}}))]
#[case::not_equal("n != 5", json!({"bool": {"filter": [{"exists": {"field": "n"}}], "must_not": [{"term": {"n": 5}}]}}))]
#[case::greater("n > 5", json!({"range": {"n": {"gt": 5}}}))]
#[case::between("n BETWEEN 1 AND 2", json!({"range": {"n": {"gte": 1, "lte": 2}}}))]
#[case::not_in("k NOT IN ('a')", json!({"bool": {"must_not": [{"terms": {"k": ["a"]}}]}}))]
#[case::like("t LIKE 'a%b_\\%'", json!({"wildcard": {"t": {"value": "a*b?%", "case_insensitive": true}}}))]
#[case::null("k IS NULL", json!({"bool": {"must_not": [{"exists": {"field": "k"}}]}}))]
#[case::or("k = 'a' OR n < 1", json!({"bool": {"should": [{"term": {"k": "a"}}, {"range": {"n": {"lt": 1}}}], "minimum_should_match": 1}}))]
fn conditions_become_queries(#[case] condition: &str, #[case] expected: Value) {
    assert_eq!(query(condition), expected);
}

#[test]
fn order_limit_and_offset_become_sort_size_and_from() {
    let select = parse("SELECT k FROM a ORDER BY n DESC, s LIMIT 5 OFFSET 2")
        .unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(
        body(&select, &mappings()),
        Ok(
            json!({"query": {"match_all": {}}, "from": 2, "size": 5, "sort": [
                {"n": {"order": "desc", "missing": "_last"}},
                {"s.raw": {"order": "asc", "missing": "_first"}},
            ]})
        )
    );
}

#[rstest]
#[case::unknown("SELECT k FROM a WHERE zz = 1")]
#[case::text_order("SELECT k FROM a ORDER BY t")]
fn fields_that_do_not_fit_are_refused(#[case] sql: &str) {
    let select = parse(sql).unwrap_or_else(|error| panic!("{error:?}"));

    assert!(body(&select, &mappings()).is_err());
}
