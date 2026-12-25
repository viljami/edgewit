//! Words of a text in `nested` objects: they are found within one object.

use insta::assert_json_snapshot;
use serde_json::json;

use super::{hits, index, nested};

/// Words of one object, near each other or not, in one text of it or two.
#[tokio::test]
async fn words_are_found_within_an_object() {
    let docs = [
        json!({"n": 0, "items": [{"x": "red oak"}, {"x": "lamp desk"}]}),
        json!({"n": 1, "items": [{"x": ["red", "oak lamp"], "p": 1}, {"x": "", "p": 2}, {"p": 3}]}),
        json!({"n": 2, "items": [{"p": 1}, {"x": "oak red lamp", "p": 2}]}),
        json!({"n": 3, "items": [{"x": "red"}, {"x": ["oak"]}, {"x": "red red oak"}]}),
    ];
    let words = |query: &str| json!({"match": {"items.x": {"query": query, "operator": "and"}}});
    let near = |query: &str, slop: u32| json!({"match_phrase": {"items.x": {"query": query, "slop": slop}}});
    let mut queries = vec![
        words("red oak"),
        words("oak lamp"),
        near("red oak", 0),
        near("oak lamp", 0),
        near("oak lamp", 50),
        near("red oak", 200),
        near("red lamp", 1),
        json!({"match": {"items.x": {"query": "red oak lamp", "minimum_should_match": 2}}}),
        json!({"bool": {"must": [words("lamp")], "must_not": [words("red")]}}),
        json!({"bool": {"must": [words("oak"), {"range": {"items.p": {"gte": 2}}}]}}),
        json!({"bool": {"must_not": [words("oak")]}}),
    ];
    for query in &mut queries {
        *query = json!({"bool": {"filter": nested("items", query.take())}});
    }
    let mut t = index("nested-words", &docs).await;
    let mut lines = Vec::new();
    for query in &queries {
        lines.push(format!("{query} => {}", hits(&mut t, query).await));
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}
