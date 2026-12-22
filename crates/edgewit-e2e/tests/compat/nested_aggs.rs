//! `nested` and `reverse_nested` aggregations: the objects of a `nested` field, and the documents they are in, in
//! buckets of their own.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/nested/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/reverse-nested/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::{
    generated::Random,
    nested_query::{KEYS, index, nested, object, orders},
    transcript::Transcript,
};

/// A `nested` aggregation of the objects at `path`, called `in`, with `subs` inside.
fn of(path: &str, subs: &Value) -> Value {
    json!({"in": {"nested": {"path": path}, "aggs": subs}})
}

/// A `reverse_nested` aggregation, back to the document or the objects at `path`, called `out`.
fn back(path: Option<&str>, subs: &Value) -> Value {
    let to = path.map_or_else(|| json!({}), |path| json!({"path": path}));
    json!({"out": {"reverse_nested": to, "aggs": subs}})
}

/// The aggregations of a search with `query` for each of `aggs`.
async fn results(t: &mut Transcript, query: &Value, aggs: Vec<Value>) -> Vec<Value> {
    let mut results = Vec::new();
    for aggs in aggs {
        let body = json!({"size": 0, "query": query, "aggs": aggs}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        results.push(json!({"aggs": aggs, "result": answer["aggregations"]}));
    }
    results
}

fn everything() -> Value {
    json!({"match_all": {}})
}

#[tokio::test]
async fn objects_fall_in_buckets_of_their_own() {
    let avg = json!({"p": {"avg": {"field": "items.p"}}});
    let aggs = vec![
        of("items", &json!({})),
        of(
            "items",
            &json!({"k": {"terms": {"field": "items.k"}, "aggs": avg}}),
        ),
        of(
            "items",
            &json!({
                "stats": {"stats": {"field": "items.p"}}, "count": {"value_count": {"field": "items.k"}},
                "distinct": {"cardinality": {"field": "items.k"}}, "missing": {"sum": {"field": "items.p", "missing": 3}},
                "percent": {"percentiles": {"field": "items.p", "percents": [50, 90]}},
            }),
        ),
        of(
            "items",
            &json!({"h": {"histogram": {"field": "items.p", "interval": 25}, "aggs": avg}}),
        ),
        of(
            "items",
            &json!({"r": {"range": {"field": "items.p", "ranges": [{"to": 5}, {"from": 5}]}, "aggs": avg}}),
        ),
        of("items", &json!({"f": {"terms": {"field": "items.f"}}})),
        of(
            "items",
            &json!({"root": {"terms": {"field": "n"}}, "deeper": {"sum": {"field": "items.parts.v"}}}),
        ),
        of(
            "items.parts",
            &json!({"u": {"terms": {"field": "items.parts.u"}, "aggs": {"v": {"sum": {"field": "items.parts.v"}}}}}),
        ),
        of(
            "items",
            &json!({"k": {"terms": {"field": "items.k"}, "aggs": of("items.parts", &json!({"v": {"sum": {"field": "items.parts.v"}}}))}}),
        ),
        of("zz", &json!({"k": {"terms": {"field": "zz.k"}}})),
        json!({"in": {"nested": {"path": "items"}, "meta": {"a": 1}, "aggs": {"p": {"max": {"field": "items.p"}, "meta": {"b": 2}}}}}),
    ];
    let mut t = orders("nested-agg").await;
    let results = results(&mut t, &everything(), aggs).await;
    t.finish().await;
    assert_eq!(results[0]["result"]["in"]["doc_count"], 109);
    assert_json_snapshot!(results);
}

#[tokio::test]
async fn documents_are_counted_once_for_all_their_objects() {
    let n = json!({"n": {"terms": {"field": "n"}}, "sum": {"sum": {"field": "n"}}});
    let aggs = vec![
        of("items", &back(None, &n)),
        of(
            "items",
            &json!({"k": {"terms": {"field": "items.k"}, "aggs": back(None, &n)}}),
        ),
        of(
            "items",
            &json!({"h": {"histogram": {"field": "items.p", "interval": 25}, "aggs": back(None, &json!({}))}}),
        ),
        of(
            "items",
            &json!({"r": {"range": {"field": "items.p", "ranges": [{"to": 50}, {"from": 5}]}, "aggs": back(None, &json!({}))}}),
        ),
        of(
            "items.parts",
            &json!({"u": {"terms": {"field": "items.parts.u"}, "aggs": back(Some("items"), &json!({"k": {"terms": {"field": "items.k"}}}))}}),
        ),
        of(
            "items.parts",
            &json!({"u": {"terms": {"field": "items.parts.u"}, "aggs": back(None, &n)}}),
        ),
        of(
            "items",
            &json!({"k": {"terms": {"field": "items.k"}, "aggs": of("items.parts", &back(Some("items"), &json!({"p": {"max": {"field": "items.p"}}})))}}),
        ),
        of(
            "items",
            &json!({"k": {"terms": {"field": "items.k"}, "aggs": back(None, &of("items", &json!({"p": {"sum": {"field": "items.p"}}})))}}),
        ),
    ];
    let mut t = orders("nested-agg-back").await;
    let results = results(&mut t, &everything(), aggs).await;
    t.finish().await;
    assert_json_snapshot!(results);
}

#[tokio::test]
async fn a_query_chooses_documents_not_objects() {
    let query = json!({"bool": {
        "must": [nested("items", json!({"term": {"items.p": 5}}))], "filter": [{"range": {"n": {"lt": 8}}}],
    }});
    let p = json!({"p": {"avg": {"field": "items.p"}}});
    let aggs = vec![
        of("items", &json!({"k": {"terms": {"field": "items.k"}}})),
        json!({"n": {"terms": {"field": "n"}, "aggs": of("items", &p)}}),
        json!({"n": {"terms": {"field": "n", "order": {"in>p": "desc"}}, "aggs": of("items", &p)}}),
        json!({"n": {"terms": {"field": "n", "order": {"in": "asc"}}, "aggs": of("items", &p)}}),
        json!({"n": {"histogram": {"field": "n", "interval": 1}, "aggs": {
            "in": of("items", &p)["in"], "change": {"derivative": {"buckets_path": "in>p"}},
            "sum": {"cumulative_sum": {"buckets_path": "in>_count"}},
        }}}),
    ];
    let mut t = orders("nested-agg-query").await;
    let results = results(&mut t, &query, aggs).await;
    t.finish().await;
    assert_json_snapshot!(results);
}

#[tokio::test]
async fn bad_nested_aggregations_are_refused() {
    let aggs = [
        json!({"in": {"nested": {}}}),
        json!({"in": {"nested": "x"}}),
        json!({"in": {"nested": {"path": 3}}}),
        json!({"in": {"nested": {"path": "items", "foo": 1}}}),
        json!({"in": {"nested": {"path": "items", "foo": "x"}}}),
        json!({"in": {"nested": {"path": {"a": 1}}}}),
        json!({"in": {"nested": {"path": "n"}}}),
        json!({"in": {"nested": {"path": "items.o"}}}),
        back(None, &json!({})),
        json!({"n": {"terms": {"field": "n"}, "aggs": back(None, &json!({}))}}),
        of("items", &json!({"out": {"reverse_nested": {"foo": 1}}})),
        of("items", &json!({"out": {"reverse_nested": {"foo": "x"}}})),
        of("items", &back(Some("n"), &json!({}))),
        of("items", &back(Some("zz"), &json!({}))),
        of("items", &back(Some("items"), &json!({}))),
        of("items", &json!({"p": {"avg": {"field": "items.k"}}})),
    ];
    let mut t = orders("nested-agg-errors").await;
    let mut errors = Vec::new();
    for aggs in aggs {
        let body = json!({"size": 0, "aggs": aggs}).to_string();
        let answer = t.send("POST", "/{index}/_search", Some(&body)).await;
        errors.push(json!({
            "aggs": aggs, "error": answer["error"]["root_cause"], "type": answer["error"]["type"],
            "status": answer["status"], "result": answer["aggregations"],
        }));
    }
    t.finish().await;
    assert_json_snapshot!(errors, {
        "[].error[].index" => "[index]", "[].error[].index_uuid" => "[index_uuid]",
    });
}

/// An aggregation of the objects at `path` (the document when it is empty), with others up to `depth` levels inside.
fn bucket(random: &mut Random, path: &str, depth: usize) -> Value {
    let subs = |random: &mut Random, path: &str| {
        if depth == 0 {
            json!({})
        } else {
            bucket(random, path, depth - 1)
        }
    };
    let (keyword, number) = match path {
        "" => ("t", "n"),
        "items" => ("items.k", "items.p"),
        _ => ("items.parts.u", "items.parts.v"),
    };
    let metrics = json!({"sum": {"sum": {"field": number}}, "max": {"max": {"field": number}}});
    match (random.below(6), path) {
        (0, _) => metrics,
        (1, _) if !path.is_empty() => {
            json!({"key": {"terms": {"field": keyword}, "aggs": subs(random, path)}})
        }
        (2, _) => {
            json!({"number": {"histogram": {"field": number, "interval": 3}, "aggs": subs(random, path)}})
        }
        (_, "") => of("items", &subs(random, "items")),
        (3, "items") => of("items.parts", &subs(random, "items.parts")),
        (4, "items.parts") => back(Some("items"), &subs(random, "items")),
        _ => back(None, &subs(random, "")),
    }
}

#[tokio::test]
async fn generated_nested_aggregations_give_the_same_buckets() {
    let mut random = Random(0x5eed_a995);
    let docs: Vec<Value> = (0..200)
        .map(|n| {
            let items: Vec<Value> = (0..random.below(6))
                .map(|_| {
                    let mut item = object(&mut random, true);
                    if random.chance(20) {
                        item["k"] = json!([random.pick(&KEYS), random.pick(&KEYS)]);
                    }
                    item
                })
                .collect();
            json!({"n": n % 10, "items": items})
        })
        .collect();
    let mut t = index("gen-nested-agg", &docs).await;
    let mut aggs: Vec<Value> = Vec::new();
    while aggs.len() < 100 {
        let next = bucket(&mut random, "", 4);
        if next.get("in").is_some() || next.get("number").is_some() {
            aggs.push(next);
        }
    }
    let lines: Vec<String> = results(&mut t, &json!({"range": {"n": {"gte": 2}}}), aggs)
        .await
        .into_iter()
        .map(|result| result.to_string())
        .collect();
    t.finish().await;
    assert_json_snapshot!(lines);
}
