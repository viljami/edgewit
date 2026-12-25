use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    json_tree,
    mapping::Mappings,
    search::{describe::describe, query},
};

fn both(field: &str, low: &str, high: &str) -> String {
    format!(
        "IndexOrDocValuesQuery(indexQuery={field}:<ranges:[{low} : {high}]>, \
         dvQuery=BinaryDocValuesRangeQuery(fieldName=,from={low},to={high}))"
    )
}

#[rstest]
#[case::range(json!({"range": {"i": {"gt": 7}}}), &both("i", "8", "2147483647"))]
#[case::one_value(json!({"range": {"i": {"gte": 7, "lte": 7}}}), &both("i", "7", "7"))]
#[case::nothing_between(json!({"range": {"i": {"gt": 7, "lt": 8}}}),
    "IndexOrDocValuesQuery(indexQuery=MatchNoDocsQuery(\"range didn't intersect anything\"), \
     dvQuery=BinaryDocValuesRangeQuery(fieldName=,from=8,to=7))")]
#[case::without_bounds(json!({"range": {"i": {}}}), "ConstantScore(FieldExistsQuery [field=i])")]
#[case::without_doc_values(json!({"range": {"index": {"gte": 7}}}), "index:<ranges:[7 : 2147483647]>")]
#[case::exists_without_doc_values(json!({"exists": {"field": "index"}}), "ConstantScore(_field_names:index)")]
#[case::exists(json!({"exists": {"field": "i"}}), "ConstantScore(FieldExistsQuery [field=i])")]
#[case::term(json!({"term": {"i": 7}}), &both("i", "7", "7"))]
#[case::terms(json!({"terms": {"i": [8, 7]}}), &format!("ConstantScore({} {})", both("i", "8", "8"), both("i", "7", "7")))]
#[case::no_terms(json!({"terms": {"i": []}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
fn queries_on_ranges_are_shown_as_in_lucene(#[case] body: Value, #[case] expected: &str) {
    let mappings = Mappings::parse(&json!({"properties": {
        "i": {"type": "integer_range"},
        "index": {"type": "integer_range", "doc_values": false},
    }}))
    .unwrap();
    let node = json_tree::parse(&body.to_string()).unwrap();
    assert_eq!(describe(&query::parse(&node).unwrap(), &mappings), expected);
}
