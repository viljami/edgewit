//! Which `knn` queries are read, and what is said of the others. The texts are those of OpenSearch 3.10.1.

use std::fmt::Write as _;

use insta::assert_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Knn, Limit};
use crate::{
    json_tree,
    search::query::{self, Query},
};

/// Reads the query `{"knn": <body>}`.
fn read(body: &Value) -> Result<Knn, String> {
    let node = json_tree::parse(&json!({"knn": body}).to_string()).unwrap();
    match query::parse(&node) {
        Ok(Query::Knn(query)) => Ok(query),
        Ok(other) => panic!("not a knn: {other:?}"),
        Err(err) => {
            let mut text = err.reason.clone();
            if let Some(cause) = err.detail.and_then(|detail| detail.cause) {
                write!(text, " <- {}", cause.reason).unwrap();
            }
            Err(text)
        }
    }
}

/// Reads a query on `v` for the vector [1, 1] with `params`.
fn on_v(params: &Value) -> Result<Knn, String> {
    let mut all = json!({"vector": [1, 1]});
    for (name, value) in params.as_object().unwrap() {
        all[name] = value.clone();
    }
    read(&json!({"v": all}))
}

#[test]
fn everything_that_a_query_may_have() {
    let query = on_v(&json!({
        "vector": ["1", 2.5], "k": "3", "boost": 2, "ignore_unmapped": true, "expand_nested_docs": "true",
        "filter": {"term": {"k": "a"}}, "_name": "n", "method_parameters": {"ef_search": 1, "nprobes": 1},
        "rescore": {"oversample_factor": 100},
    }))
    .unwrap();

    let filter = query.filter.as_deref();
    assert!(
        matches!(filter, Some(Query::Term { field, .. }) if field == "k"),
        "{filter:?}"
    );
    assert_eq!(
        Knn {
            filter: None,
            ..query
        },
        Knn {
            field: "v".to_owned(),
            vector: vec![1.0, 2.5],
            limit: Limit::Nearest(3),
            filter: None,
            ignore_unmapped: true,
            expand_nested_docs: true,
            oversample: Some(100.0),
            boost: 2.0,
        }
    );
}

#[rstest]
#[case::whole_part(json!({"k": 1.9}), Limit::Nearest(1))]
#[case::most(json!({"k": 10000}), Limit::Nearest(10_000))]
#[case::distance(json!({"max_distance": -1}), Limit::Distance(-1.0))]
#[case::score(json!({"min_score": 0.5, "rescore": true}), Limit::Score(0.5))]
#[case::rescored(json!({"k": 1, "rescore": {"oversample_factor": 1}}), Limit::Nearest(1))]
fn a_limit(#[case] params: Value, #[case] limit: Limit) {
    let query = on_v(&params).unwrap();

    assert_eq!(query.limit, limit);
    assert_eq!(
        (query.ignore_unmapped, query.expand_nested_docs, query.boost),
        (false, false, 1.0)
    );
}

#[test]
fn parameters_that_are_refused() {
    let params = [
        json!({}),
        json!({"k": 0}),
        json!({"k": 10001}),
        json!({"k": "x"}),
        json!({"k": null}),
        json!({"k": 1, "min_score": 1}),
        json!({"k": 1, "max_distance": 1}),
        json!({"min_score": 1, "max_distance": 1}),
        json!({"min_score": 0}),
        json!({"k": 1, "x": 1}),
        json!({"k": 1, "boost": "x"}),
        json!({"k": 1, "boost": -1}),
        json!({"k": 1, "vector": null}),
        json!({"k": 1, "vector": {}}),
        json!({"k": 1, "vector": []}),
        json!({"k": 1, "vector": [1, "a"]}),
        json!({"k": 1, "filter": []}),
        json!({"k": 1, "filter": {"x": {}}}),
        json!({"k": 1, "ignore_unmapped": "x"}),
        json!({"k": 1, "ignore_unmapped": []}),
        json!({"k": 1, "method_parameters": 5}),
        json!({"k": 1, "method_parameters": {}}),
        json!({"k": 1, "method_parameters": {"x": 1}}),
        json!({"k": 1, "method_parameters": {"ef_search": "x"}}),
        json!({"k": 1, "method_parameters": {"ef_search": 0}}),
        json!({"k": 1, "rescore": 5}),
        json!({"k": 1, "rescore": {"x": 1}}),
        json!({"k": 1, "rescore": {"oversample_factor": 0.5}}),
        json!({"k": 1, "rescore": {"oversample_factor": 101}}),
    ];
    let mut out = String::new();
    for params in params {
        writeln!(out, "{params}\n  {}", on_v(&params).unwrap_err()).unwrap();
    }

    assert_snapshot!(out, @r#"
    {}
      [knn] requires exactly one of k, distance or score to be set
    {"k":0}
      [knn] requires k to be in the range (0, 10000]
    {"k":10001}
      [knn] requires k to be in the range (0, 10000]
    {"k":"x"}
      [1:18] [knn] failed to parse field [k]
    {"k":null}
      [1:18] [knn] k doesn't support values of type: VALUE_NULL
    {"k":1,"min_score":1}
      [knn] requires exactly one of k, distance or score to be set
    {"k":1,"max_distance":1}
      [knn] requires exactly one of k, distance or score to be set
    {"max_distance":1,"min_score":1}
      [knn] requires exactly one of k, distance or score to be set
    {"min_score":0}
      [knn] requires minScore to be greater than 0
    {"k":1,"x":1}
      [1:35] [knn] unknown field [x]
    {"boost":"x","k":1}
      [1:22] [knn] failed to parse field [boost]
    {"boost":-1,"k":1}
      negative [boost] are not allowed in [knn], use a value between 0 and 1 to deboost
    {"k":1,"vector":null}
      [1:29] [knn] vector doesn't support values of type: VALUE_NULL
    {"k":1,"vector":{}}
      [1:29] [knn] vector doesn't support values of type: START_OBJECT
    {"k":1,"vector":[]}
      [1:30] [knn] failed to parse field [vector]
    {"k":1,"vector":[1,"a"]}
      [1:32] [knn] failed to parse field [vector]
    {"filter":[],"k":1}
      [1:23] [knn] filter doesn't support values of type: START_ARRAY
    {"filter":{"x":{}},"k":1}
      [1:28] [knn] failed to parse field [filter] <- unknown query [x]
    {"ignore_unmapped":"x","k":1}
      [1:32] [knn] failed to parse field [ignore_unmapped]
    {"ignore_unmapped":[],"k":1}
      [1:32] [knn] ignore_unmapped doesn't support values of type: START_ARRAY
    {"k":1,"method_parameters":5}
      [1:40] [knn] method_parameters doesn't support values of type: VALUE_NUMBER
    {"k":1,"method_parameters":{}}
      [1:41] [knn] failed to parse field [method_parameters] <- method_parameters cannot be empty
    {"k":1,"method_parameters":{"x":1}}
      [1:46] [knn] failed to parse field [method_parameters] <- [knn] unknown method parameter found [x]
    {"k":1,"method_parameters":{"ef_search":"x"}}
      [1:56] [knn] failed to parse field [method_parameters] <- ef_search value must be an integer
    {"k":1,"method_parameters":{"ef_search":0}}
      [knn] errors in method parameter [Validation Failed: 1: Validation Failed: 1: ef_search should be greater than 0;;]
    {"k":1,"rescore":5}
      [1:30] [knn] rescore doesn't support values of type: VALUE_NUMBER
    {"k":1,"rescore":{"x":1}}
      [1:35] [knn] failed to parse field [rescore] <- [1:31] [rescore] unknown field [x]
    {"k":1,"rescore":{"oversample_factor":0.5}}
      [knn] errors in rescore parameter [Validation Failed: 1: Oversample factor [0.500000] cannot be less than [1.000000];]
    {"k":1,"rescore":{"oversample_factor":101}}
      [knn] errors in rescore parameter [Validation Failed: 1: Oversample factor [101.000000] cannot be more than [100.000000];]
    "#);
}

#[test]
fn bodies_that_are_refused() {
    let bodies = [
        json!({}),
        json!([]),
        json!({"v": 5}),
        json!({"v": []}),
        json!({"v": [1, 1]}),
        json!({"v": ["1"]}),
        json!({"v": {}}),
        json!({"v": {"vector": [1], "k": 1}, "w": {"vector": [1], "k": 1}}),
    ];
    let mut out = String::new();
    for body in bodies {
        writeln!(out, "{body}\n  {}", read(&body).unwrap_err()).unwrap();
    }

    assert_snapshot!(out, @r#"
    {}
      [knn] field 'vector' requires to be non-null and non-empty
    []
      [knn] query malformed, no start_object after query name
    {"v":5}
      [1:13] Failed to parse list:  expecting START_ARRAY but got VALUE_NUMBER
    {"v":[]}
      [knn] field 'vector' requires to be non-null and non-empty
    {"v":[1,1]}
      [knn] requires exactly one of k, distance or score to be set
    {"v":["1"]}
      [knn] field 'vector' requires to be an array of numbers
    {"v":{}}
      [knn] requires query vector
    {"v":{"k":1,"vector":[1]},"w":{"k":1,"vector":[1]}}
      [knn] query doesn't support multiple fields, found [v] and [w]
    "#);
}
