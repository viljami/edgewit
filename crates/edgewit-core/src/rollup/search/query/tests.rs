use rstest::rstest;
use serde_json::{Value, json};

use super::rewrite;
use crate::{
    json_tree,
    rollup::{Job, search::fields::Fields},
};

/// `query`, or why it is refused, for a job with the terms of `s`, `as` and `s2`.
pub fn rewritten(query: &Value) -> Result<Value, String> {
    let body = json!({"rollup": {
        "source_index": "a", "target_index": "b", "description": "", "page_size": 1,
        "schedule": {"interval": {"period": 1, "unit": "Days"}},
        "dimensions": [
            {"date_histogram": {"source_field": "t", "fixed_interval": "1h"}},
            {"terms": {"source_field": "s"}}, {"terms": {"source_field": "as"}}, {"terms": {"source_field": "s2"}}
        ]
    }});
    let job = Job::parse("j", body.to_string().as_bytes(), 0).unwrap();
    let query = json_tree::parse(&query.to_string()).unwrap();
    rewrite(&query, &mut Fields::of(&job)).map_err(|error| error.reason)
}

const OPTIONS: &str = "The match_phrase query is currently not supported with analyzer/slop/zero_terms_query in rollups";

#[rstest]
#[case::phrase(json!({"match_phrase": {"s": "a b"}}), Ok(json!({"match_phrase": {"s.terms": "a b"}})))]
#[case::defaults(
    json!({"match_phrase": {"s": {"query": "a", "slop": 0, "zero_terms_query": "NONE", "boost": 2}}}),
    Ok(json!({"match_phrase": {"s.terms": {"query": "a", "slop": 0, "zero_terms_query": "NONE", "boost": 2}}}))
)]
#[case::slop(json!({"match_phrase": {"s": {"query": "a", "slop": 1}}}), Err(OPTIONS))]
#[case::none(json!({"match_phrase": {"s": {"query": "a", "zero_terms_query": "all"}}}), Err(OPTIONS))]
#[case::analyzer(json!({"match_phrase": {"s": {"query": "a", "analyzer": "standard"}}}), Err(OPTIONS))]
#[case::beside(
    json!({"bool": {"must": {"term": {"s": "a"}}, "should": [{"term": {"as": 1}}], "minimum_should_match": 1, "boost": 2}}),
    Ok(json!({"bool": {
        "must": {"term": {"s.terms": "a"}}, "should": [{"term": {"as.terms": 1}}], "minimum_should_match": 1, "boost": 2
    }}))
)]
fn a_query_names_the_fields_of_the_job(
    #[case] query: Value,
    #[case] expected: Result<Value, &str>,
) {
    assert_eq!(rewritten(&query), expected.map_err(str::to_owned));
}
