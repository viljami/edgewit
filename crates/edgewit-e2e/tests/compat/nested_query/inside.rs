//! Objects in objects: conditions on both, scores of the inner ones, their text, sorts and aggregations (ADR 0281).

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use super::{hits, index, nested, with};
use crate::{generated::Random, transcript::Transcript};

const WORDS: [&str; 4] = ["red", "rod", "oak", "red oak"];

/// Orders with up to three items, each with up to four parts.
async fn orders(prefix: &str) -> Transcript {
    let mut random = Random(0x9a27);
    let docs: Vec<Value> = (0..60)
        .map(|n| {
            let items: Vec<Value> = (0..random.below(4))
                .map(|_| {
                    let parts: Vec<Value> = (0..random.below(5))
                        .map(|_| {
                            let mut part = json!({"v": random.below(6), "w": random.pick(&WORDS)});
                            if random.chance(70) {
                                part["u"] = random.pick(&WORDS).into();
                            }
                            part
                        })
                        .collect();
                    let k = random.pick(&WORDS);
                    json!({"k": k, "p": random.below(6), "x": random.pick(&WORDS), "parts": parts})
                })
                .collect();
            json!({"n": n, "items": items})
        })
        .collect();
    index(prefix, &docs).await
}

/// Queries on the parts of an item.
fn parts() -> Vec<Value> {
    vec![
        json!({"match_all": {}}),
        json!({"range": {"items.parts.v": {"gte": 4}}}),
        json!({"bool": {"must": [{"term": {"items.parts.u": "red"}}, {"range": {"items.parts.v": {"lt": 3}}}]}}),
        json!({"bool": {"must_not": {"exists": {"field": "items.parts.u"}}}}),
        json!({"match": {"items.parts.w": "red oak"}}),
        json!({"match_phrase": {"items.parts.w": "red oak"}}),
        json!({"function_score": {"query": {"term": {"items.parts.w": "oak"}}, "field_value_factor": {"field": "items.parts.v"}}}),
    ]
}

#[tokio::test]
async fn objects_match_by_the_objects_in_them() {
    let mut t = orders("nested-inside").await;
    let mut lines = Vec::new();
    for query in parts() {
        for mode in ["avg", "sum", "min", "max", "none"] {
            let inside = with(
                "items.parts",
                query.clone(),
                json!({"score_mode": mode, "boost": 2}),
            );
            let own = json!({"match": {"items.x": "oak"}});
            for query in [
                inside.clone(),
                with("items", inside.clone(), json!({"score_mode": "sum"})),
                nested("items", json!({"bool": {"must": [own, inside]}})),
                nested(
                    "items",
                    json!({"bool": {"should": [own, inside, {"term": {"items.k": "red"}}]}}),
                ),
                nested("items", json!({"bool": {"must": own, "must_not": inside}})),
            ] {
                lines.push(format!("{query} => {}", hits(&mut t, &query).await));
            }
        }
    }
    t.finish().await;
    assert_json_snapshot!(lines);
}

#[tokio::test]
async fn aggregations_and_sorts_go_from_objects_to_objects() {
    let mut t = orders("nested-inside-aggs").await;
    let within = |path: &str, aggs: Value| json!({"nested": {"path": path}, "aggs": aggs});
    let back = |path: &str, aggs: Value| json!({"reverse_nested": {"path": path}, "aggs": aggs});
    let sum = json!({"sum": {"field": "items.parts.v"}});
    let by_part = |aggs: Value| json!({"terms": {"field": "items.parts.u"}, "aggs": aggs});
    let by_item = |aggs: Value| json!({"terms": {"field": "items.k"}, "aggs": aggs});
    let of_items = json!({"avg": {"field": "items.p"}});
    let mut answers = Vec::new();
    for aggs in [
        within(
            "items",
            json!({"b": by_item(json!({"c": within("items.parts", json!({"d": sum}))}))}),
        ),
        within(
            "items",
            json!({"b": within("items.parts", json!({"c": by_part(json!({"d": sum}))}))}),
        ),
        within(
            "items.parts",
            json!({"b": by_part(json!({"c": back("items", json!({"d": of_items}))}))}),
        ),
        within(
            "items",
            json!({"b": within("items.parts", json!({"c": by_part(json!({"d": {"reverse_nested": {}}}))}))}),
        ),
        within(
            "items",
            json!({"b": {"filter": {"range": {"items.p": {"gte": 3}}}, "aggs": {"c": within("items.parts", json!({"d": sum}))}}}),
        ),
    ] {
        let body = json!({"size": 0, "aggs": {"a": aggs}}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        answers.push(json!({"aggs": aggs, "answer": answer["aggregations"]["a"]}));
    }
    let red = json!({"term": {"items.k": "red"}});
    let low = json!({"range": {"items.parts.v": {"lt": 4}}});
    for nested in [
        json!({"path": "items", "nested": {"path": "items.parts"}}),
        json!({"path": "items", "filter": red, "nested": {"path": "items.parts", "filter": low}}),
        json!({"path": "items.parts", "filter": low}),
    ] {
        let sort = json!([{"items.parts.v": {"order": "desc", "mode": "sum", "nested": nested}}, {"n": "asc"}]);
        let body = json!({"size": 100, "sort": sort, "_source": false}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        let hits = answer["hits"]["hits"].as_array();
        let sorts: Vec<String> = hits
            .into_iter()
            .flatten()
            .map(|hit| hit["sort"].to_string())
            .collect();
        answers.push(json!({"nested": nested, "sorts": sorts.join(" ")}));
    }
    t.finish().await;
    assert_json_snapshot!(answers);
}

/// Inside a `nested` aggregation, a query may ask for words and for the objects inside, and a field of the document has
/// no value (ADR 0282).
#[tokio::test]
async fn filters_of_objects_ask_for_words_and_objects_in_them() {
    let mut t = orders("nested-filters").await;
    let part = |query: Value| nested("items.parts", query);
    let low = json!({"range": {"items.parts.v": {"lt": 2}}});
    let average = json!({"d": {"avg": {"field": "items.p"}}});
    let mut answers = Vec::new();
    for aggs in [
        json!({"b": {"filter": {"match": {"items.x": "red oak"}}, "aggs": average}}),
        json!({"b": {"filter": {"match_phrase": {"items.x": "red oak"}}, "aggs": {"c": {"reverse_nested": {}}}}}),
        json!({"b": {"filter": {"bool": {"must_not": {"match": {"items.x": "oak"}}}}, "aggs": average}}),
        json!({"b": {"filters": {"filters": {
            "word": {"term": {"items.x": "rod"}}, "start": {"prefix": {"items.x": "r"}}, "part": part(low.clone()),
        }}, "aggs": average}}),
        json!({"b": {"terms": {"field": "items.k"}, "aggs": {"c": {"filter": part(json!({"match": {"items.parts.w": "red"}}))}}}}),
        json!({"b": {"filter": {"bool": {"must": {"match": {"items.x": "red"}}, "must_not": part(low)}}, "aggs": average}}),
        json!({"b": {"nested": {"path": "items.parts"}, "aggs": {"c": {"filter": {"match": {"items.parts.w": "red"}}}}}}),
        json!({"b": {"max": {"field": "n"}}, "c": {"terms": {"field": "n"}}, "d": {"missing": {"field": "n"}}, "e": {"value_count": {"field": "items.parts.v"}}}),
    ] {
        let body = json!({"size": 0, "aggs": {"a": {"nested": {"path": "items"}, "aggs": aggs}}});
        let body = body.to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        answers.push(json!({"aggs": aggs, "answer": answer["aggregations"]["a"]}));
    }
    t.finish().await;
    assert_json_snapshot!(answers);
}
