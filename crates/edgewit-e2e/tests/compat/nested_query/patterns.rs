//! Patterns, and queries that stand for others, beside another condition on the same object.

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use super::{hits, index, nested};
use crate::generated::Random;

const WORDS: [&str; 6] = ["red", "rod", "Reed", "rode", "oak", "lamp"];

fn conditions() -> Vec<Value> {
    vec![
        json!({"prefix": {"items.k": "r"}}),
        json!({"prefix": {"items.k": {"value": "re", "case_insensitive": true, "boost": 2}}}),
        json!({"wildcard": {"items.k": "*d*"}}),
        json!({"regexp": {"items.k": "r[eo]de?"}}),
        json!({"term": {"items.k": {"value": "reed", "case_insensitive": true}}}),
        json!({"constant_score": {"filter": {"fuzzy": {"items.k": "rod"}}}}),
        json!({"match": {"items.k": "red"}}),
        json!({"match": {"items.p": "3"}}),
        json!({"match_phrase": {"items.k": "oak"}}),
        json!({"match": {"items.p": {"query": "red", "lenient": true}}}),
        json!({"multi_match": {"query": "red", "fields": ["items.k^2", "items.x"]}}),
        json!({"multi_match": {"query": "red oak", "type": "most_fields", "fields": ["items.k", "items.x"]}}),
        json!({"multi_match": {"query": "red oak", "fields": ["items.x"]}}),
        json!({"query_string": {"query": "items.k:r* AND NOT items.p:>3"}}),
        json!({"query_string": {"query": "red OR lamp", "default_field": "items.x"}}),
        json!({"simple_query_string": {"query": "red + oak", "fields": ["items.x"]}}),
        json!({"dis_max": {"queries": [{"term": {"items.k": "red"}}, {"match": {"items.x": "red"}}], "tie_breaker": 0.5}}),
        json!({"match_none": {}}),
        json!({"prefix": {"items.x": {"value": "r", "boost": 2}}}),
        json!({"wildcard": {"items.x": "*d*"}}),
        json!({"match_phrase_prefix": {"items.x": "ro"}}),
        json!({"fuzzy": {"items.x": "red"}}),
        json!({"fuzzy": {"items.x": {"value": "red", "rewrite": "constant_score"}}}),
        json!({"match": {"items.x": {"query": "red lamb", "fuzziness": 1}}}),
        json!({"boosting": {"positive": {"match": {"items.x": "red"}}, "negative": {"prefix": {"items.k": "r"}}, "negative_boost": 0.3, "boost": 2}}),
    ]
}

#[tokio::test]
async fn patterns_hold_within_one_object() {
    let mut random = Random(0x9a77);
    let docs: Vec<Value> = (0..60)
        .map(|n| {
            let items: Vec<Value> = (0..random.below(5))
                .map(|_| {
                    let mut item = json!({"p": random.below(6), "x": random.pick(&WORDS)});
                    match random.below(4) {
                        0 => {}
                        1 => item["k"] = json!([random.pick(&WORDS), random.pick(&WORDS)]),
                        _ => item["k"] = random.pick(&WORDS).into(),
                    }
                    item
                })
                .collect();
            json!({"n": n, "items": items})
        })
        .collect();
    let mut t = index("nested-patterns", &docs).await;
    let mut lines = Vec::new();
    for condition in conditions() {
        let few = json!({"range": {"items.p": {"gte": 2}}});
        let both = json!({"bool": {"must": [condition, few]}});
        let either = json!({"bool": {"should": [condition, few]}});
        for query in [condition, both, either] {
            let query = nested("items", query);
            lines.push(format!("{query} => {}", hits(&mut t, &query).await));
        }
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

/// What is wrong inside is told, also when no object has to be read.
#[tokio::test]
async fn errors_inside_are_told() {
    let docs = [json!({"n": 1, "items": [{"k": "red", "p": 1}]})];
    let mut t = index("nested-pattern-errors", &docs).await;
    let mut answers = Vec::new();
    for query in [
        json!({"query_string": {"query": "items.k:(red"}}),
        json!({"multi_match": {"query": "red", "fields": ["items.k"], "analyzer": "none"}}),
        json!({"regexp": {"items.k": "r["}}),
        json!({"prefix": {"items.p": "1"}}),
        json!({"match": {"items.p": "red"}}),
        json!({"dis_max": {"queries": [{"term": {"items.k": "red"}}], "tie_breaker": 2}}),
    ] {
        let both = json!({"bool": {"filter": [query, {"range": {"items.p": {"gte": 0}}}]}});
        let body = json!({"query": nested("items", both)}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        answers.push(json!({"query": query, "cause": answer["error"]["root_cause"][0]}));
    }
    t.finish().await;
    assert_json_snapshot!(answers);
}
