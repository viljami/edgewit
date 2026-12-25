//! `function_score` on the objects: their own values, dates and places, whose functions have a filter or not.

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use super::{hits, index, nested, with};
use crate::generated::Random;

const WORDS: [&str; 3] = ["red", "rod", "oak"];

fn functions() -> Vec<Value> {
    vec![
        json!({"weight": 3}),
        json!({"field_value_factor": {"field": "items.p", "factor": 1.5, "modifier": "ln1p"}}),
        json!({"field_value_factor": {"field": "items.q", "missing": 2}, "boost_mode": "sum"}),
        json!({"gauss": {"items.p": {"origin": 3, "scale": 2}}, "boost_mode": "replace"}),
        json!({"exp": {"items.q": {"origin": 1, "scale": 3, "offset": 1}, "multi_value_mode": "avg"}}),
        json!({"functions": [
            {"filter": {"term": {"items.k": "red"}}, "weight": 4},
            {"filter": {"prefix": {"items.k": "r"}}, "field_value_factor": {"field": "items.p"}, "weight": 0.5},
        ], "score_mode": "avg", "max_boost": 3, "boost": 2}),
        json!({"functions": [{"filter": {"match": {"items.x": "oak"}}, "weight": 4}, {"weight": 2}], "score_mode": "first"}),
        json!({"weight": 2, "min_score": 2}),
    ]
}

#[tokio::test]
async fn functions_score_objects() {
    let mut random = Random(0xf00d);
    let docs: Vec<Value> = (0..40)
        .map(|n| {
            let items: Vec<Value> = (0..random.below(5))
                .map(|_| {
                    let mut item = json!({"p": random.below(6), "x": random.pick(&WORDS)});
                    if random.chance(70) {
                        item["k"] = random.pick(&WORDS).into();
                    }
                    if random.chance(50) {
                        item["q"] = json!([random.below(6), random.below(6)]);
                    }
                    item
                })
                .collect();
            json!({"n": n, "items": items})
        })
        .collect();
    let mut t = index("nested-functions", &docs).await;
    t.setup(
        "PUT",
        "/{index}/_mapping",
        r#"{"properties": {"items": {"type": "nested", "properties": {"q": {"type": "long"}}}}}"#,
    )
    .await;
    let mut lines = Vec::new();
    for function in functions() {
        for query in [
            json!({"match_all": {}}),
            json!({"match": {"items.x": "red oak"}}),
        ] {
            let mut scored = function.clone();
            scored["query"] = query;
            let scored = json!({ "function_score": scored });
            for query in [
                nested("items", scored.clone()),
                with("items", scored, json!({"score_mode": "sum"})),
            ] {
                lines.push(format!("{query} => {}", hits(&mut t, &query).await));
            }
        }
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

/// A function that finds no value, or gives a score below 0, fails the search.
#[tokio::test]
async fn functions_without_a_score_fail() {
    let docs = [json!({"n": 1, "items": [{"p": 1}, {"k": "red"}]})];
    let mut t = index("nested-function-errors", &docs).await;
    let mut answers = Vec::new();
    for function in [
        json!({"field_value_factor": {"field": "items.p"}}),
        json!({"field_value_factor": {"field": "items.p", "factor": -1, "missing": 1}}),
        json!({"field_value_factor": {"field": "items.none"}}),
    ] {
        let query = nested("items", json!({"function_score": function}));
        let body = json!({ "query": query }).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        answers.push(json!({"function": function, "cause": answer["error"]["root_cause"][0]}));
    }
    t.finish().await;
    assert_json_snapshot!(answers);
}
