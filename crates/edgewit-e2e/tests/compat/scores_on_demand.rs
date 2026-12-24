//! Only a document that a search takes gets a score, so a `function_score` that cannot score a document fails the search
//! only when no other clause leaves the document out.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/function-score/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::unique_name,
};

/// Documents 1, 3 and 5 of `k: a` have an `n`, document 2 of `k: b` has none, and document 6 of `k: a`, which has none, is deleted.
async fn index() -> String {
    let index = unique_name("demand");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"}, "n": {"type": "integer"}, "m": {"type": "integer"},
            "o": {"type": "nested", "properties": {"n": {"type": "integer"}}},
        }},
    });
    ok("PUT", &format!("/{index}"), Some(&body.to_string())).await;
    for (id, doc) in [
        (1, json!({"k": "a", "n": 2, "m": 1})),
        (2, json!({"k": "b", "m": 2, "o": {"p": 1}})),
        (3, json!({"k": "a", "n": 3, "m": 3})),
        (5, json!({"k": "a", "n": 9, "m": 5})),
        (6, json!({"k": "a", "m": 6})),
    ] {
        let path = format!("/{index}/_doc/{id}");
        let (status, answer) = call("PUT", &path, Some(&doc.to_string())).await;
        assert_eq!(status, 201, "{answer}");
    }
    ok("POST", &format!("/{index}/_refresh"), None).await;
    ok("DELETE", &format!("/{index}/_doc/6?refresh=true"), None).await;
    index
}

/// `n` as a score, with the `options` of a `function_score`.
fn by_n(options: &Value) -> Value {
    let mut inner = json!({"field_value_factor": {"field": "n"}});
    for (name, value) in options.as_object().into_iter().flatten() {
        inner[name] = value.clone();
    }
    json!({"function_score": inner})
}

fn only_a(clause: &str, scored: &Value) -> Value {
    json!({"query": {"bool": {"filter": {"term": {"k": "a"}}, clause: scored}}})
}

#[rstest]
#[case::filter(only_a("must", &by_n(&json!({}))), json!([["5", 9.0], ["3", 3.0], ["1", 2.0]]))]
#[case::should(only_a("should", &by_n(&json!({}))), json!([["5", 9.0], ["3", 3.0], ["1", 2.0]]))]
#[case::must_not(
    json!({"query": {"bool": {"must_not": {"term": {"k": "b"}}, "must": by_n(&json!({}))}}}),
    json!([["5", 9.0], ["3", 3.0], ["1", 2.0]])
)]
#[case::post_filter(
    json!({"query": by_n(&json!({})), "sort": ["m"], "post_filter": {"term": {"k": "a"}}}),
    json!([["1", null], ["3", null], ["5", null]])
)]
#[case::own_query(json!({"query": by_n(&json!({"query": {"term": {"k": "a"}}, "min_score": 2.5}))}), json!([["5", 9.0], ["3", 3.0]]))]
#[case::min_score(only_a("must", &by_n(&json!({"min_score": 2.5}))), json!([["5", 9.0], ["3", 3.0]]))]
#[case::sorted_by_a_field(
    json!({"query": by_n(&json!({})), "sort": ["m"]}),
    json!([["1", null], ["2", null], ["3", null], ["5", null]])
)]
#[case::only_filtered(
    json!({"query": {"bool": {"filter": by_n(&json!({}))}}, "sort": ["m"], "track_scores": true}),
    json!([["1", 0.0], ["2", 0.0], ["3", 0.0], ["5", 0.0]])
)]
#[case::dis_max(
    only_a("must", &json!({"dis_max": {"queries": [by_n(&json!({})), {"term": {"m": 1}}]}})),
    json!([["5", 9.0], ["3", 3.0], ["1", 2.0]])
)]
#[case::boosting(
    only_a("must", &json!({"boosting": {
        "positive": by_n(&json!({})), "negative": {"term": {"m": 5}}, "negative_boost": 0.125,
    }})),
    json!([["3", 3.0], ["1", 2.0], ["5", 1.125]])
)]
#[case::filter_of_a_function(
    only_a("must", &json!({"function_score": {"functions": [
        {"filter": {"term": {"k": "b"}}, "field_value_factor": {"field": "n"}}, {"filter": {"term": {"m": 3}}, "weight": 3},
    ]}})),
    json!([["3", 3.0], ["1", 1.0], ["5", 1.0]])
)]
#[case::objects_without_scores(
    json!({"query": {"nested": {"path": "o", "score_mode": "none", "query": {
        "function_score": {"field_value_factor": {"field": "o.n"}},
    }}}}),
    json!([["2", 0.0]])
)]
#[tokio::test]
async fn a_document_left_out_needs_no_score(#[case] body: Value, #[case] hits: Value) {
    let index = index().await;
    let path = format!("/{index}/_search");
    let answer = ok("POST", &path, Some(&body.to_string())).await;
    ok("DELETE", &format!("/{index}"), None).await;

    let found = answer["hits"]["hits"].as_array().unwrap().iter();
    let found: Vec<Value> = found
        .map(|hit| json!([hit["_id"], hit["_score"]]))
        .collect();
    assert_eq!(json!(found), hits);
}

#[rstest]
#[case::search("_search", json!({"query": by_n(&json!({}))}))]
#[case::beside_a_clause("_search", json!({"query": {"bool": {"must": [{"range": {"m": {"lt": 4}}}, by_n(&json!({}))]}}}))]
#[case::min_score("_search", json!({"query": by_n(&json!({"min_score": 2.5}))}))]
#[case::min_score_of_no_hits("_search", json!({"query": by_n(&json!({"min_score": 2.5})), "size": 0}))]
#[case::must_not("_search", json!({"query": {"bool": {"must_not": by_n(&json!({"min_score": 2.5}))}}}))]
#[case::count("_count", json!({"query": by_n(&json!({"min_score": 2.5}))}))]
#[case::explain("_explain/2", json!({"query": by_n(&json!({}))}))]
#[case::delete_by_query("_delete_by_query", json!({"query": by_n(&json!({"min_score": 2.5}))}))]
#[tokio::test]
async fn a_match_without_the_field_fails(#[case] api: &str, #[case] body: Value) {
    let index = index().await;
    let path = format!("/{index}/{api}");
    let (status, answer) = call("POST", &path, Some(&body.to_string())).await;
    ok("DELETE", &format!("/{index}"), None).await;

    let cause = &answer["error"]["root_cause"][0];
    assert_eq!(status, 500, "{answer}");
    assert_eq!(cause["type"], "exception");
    assert_eq!(cause["reason"], "Missing value for field [n]");
}
