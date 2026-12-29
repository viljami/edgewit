//! What `_explain`, `_validate/query`, `highlight` and `_count` make of the queries that combine others.
//! <https://docs.opensearch.org/3.10/query-dsl/compound/index/>

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    compound_queries::{dog, fox, functions, index, scored},
    index::delete_index_quietly,
};

/// `_explain` shows how the score comes about.
#[rstest]
#[case::match_none("match_none", json!({"match_none": {}}))]
#[case::dis_max("dis_max", json!({"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.5}}))]
#[case::weight("weight", scored(json!({"weight": 2})))]
#[case::functions("functions", scored(json!({"functions": functions(), "score_mode": "sum", "boost_mode": "avg"})))]
#[case::field_value("field_value", scored(json!({"field_value_factor": {"field": "n", "factor": 2, "modifier": "log1p", "missing": 1}})))]
#[case::decay("decay", scored(json!({"gauss": {"n": {"origin": 3, "scale": 2, "offset": 1}}})))]
#[case::boosted_bool("boosted_bool", json!({"bool": {"should": [fox(), dog()], "boost": 3}}))]
#[case::boosted_twice("boosted_twice", json!({"bool": {"boost": 2, "should": [
    {"match": {"t": {"query": "fox", "boost": 1.5}}}, {"bool": {"must": [dog(), fox()], "boost": 4}}
]}}))]
#[case::boosted_dis_max("boosted_dis_max", json!({"dis_max": {"queries": [fox(), dog()], "boost": 2}}))]
#[tokio::test]
async fn explanations_show_the_functions(#[case] name: &str, #[case] query: Value) {
    let index = index().await;
    let body = json!({"query": query}).to_string();
    let (_, mut explained) = call("POST", &format!("/{index}/_explain/2"), Some(&body)).await;
    delete_index_quietly(&index).await;
    if name.ends_with("dis_max") {
        // Lucene keeps the queries of a `dis_max` by their hashes, which change from one run to the next.
        let queries = explained["explanation"]["details"].as_array_mut();
        queries
            .unwrap()
            .sort_by_key(|query| query["description"].to_string());
    }
    insta::with_settings!({snapshot_suffix => name}, {
        insta::assert_json_snapshot!(explained["explanation"]);
    });
}

/// `_validate/query` shows the queries as Lucene does. It shows the functions of a `function_score` by their addresses.
#[rstest]
#[case::match_none(
    json!({"match_none": {}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#
)]
#[case::dis_max(
    json!({"dis_max": {"queries": [fox(), dog()], "tie_breaker": 0.5, "boost": 2}}), "((t:fox | t:dog)~0.5)^2.0"
)]
#[case::boosting(
    json!({"boosting": {"positive": fox(), "negative": dog(), "negative_boost": 0.5}}),
    "FunctionScoreQuery(t:fox, scored by boost(queryboost(score(t:dog))^0.5))"
)]
#[tokio::test]
async fn validation_shows_the_queries(#[case] query: Value, #[case] shown: &str) {
    let index = index().await;
    let body = json!({"query": query}).to_string();
    let path = format!("/{index}/_validate/query?explain=true");
    let (_, valid) = call("POST", &path, Some(&body)).await;
    delete_index_quietly(&index).await;
    assert_eq!(valid["explanations"][0]["explanation"], shown);
}

/// What a query marks in the hits, and what `_count` counts.
#[tokio::test]
async fn compound_queries_highlight_and_count() {
    let index = index().await;
    let mut shown = BTreeMap::new();
    for (name, query) in [
        (
            "dis_max",
            json!({"dis_max": {"queries": [{"match": {"t": "quick"}}, dog()]}}),
        ),
        (
            "boosting",
            json!({"boosting": {"positive": fox(), "negative": dog(), "negative_boost": 0.5}}),
        ),
        (
            "function_score",
            scored(json!({"functions": functions(), "min_score": 0.7})),
        ),
    ] {
        let body = json!({"query": query, "highlight": {"fields": {"t": {}}}}).to_string();
        let (_, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array().unwrap();
        let marked: Vec<&Value> = hits.iter().map(|hit| &hit["highlight"]["t"][0]).collect();
        let body = json!({"query": query}).to_string();
        let (_, count) = call("POST", &format!("/{index}/_count"), Some(&body)).await;
        shown.insert(name, json!({"marked": marked, "count": count["count"]}));
    }
    delete_index_quietly(&index).await;
    insta::assert_json_snapshot!(shown);
}
