//! `nested` and `reverse_nested` aggregations where a comparison with OpenSearch does not reach: more documents than are
//! read at a time, on several shards and in several segments, and what Edgewit refuses.

mod common;

use std::fmt::Write as _;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// The documents in each of the segments written.
const DOCS: u64 = 2_500;

/// An index of 5,000 orders on two shards, each with the items `a`, `a` and `b`, one order in ten deleted.
async fn orders() -> AppServer {
    let server = server();
    let mapping = json!({
        "settings": {"number_of_shards": 2},
        "mappings": {"properties": {"n": {"type": "long"}, "items": {"type": "nested", "properties": {
            "k": {"type": "keyword"}, "p": {"type": "long"},
        }}}},
    });
    server
        .put("/orders")
        .json(&mapping)
        .await
        .assert_status_ok();
    for start in [0, DOCS] {
        let mut lines = String::new();
        for n in start..start + DOCS {
            let items = json!([{"k": "a", "p": 1}, {"k": "a", "p": 2}, {"k": "b", "p": n % 5}]);
            let (action, order) = (
                json!({"index": {"_id": n.to_string()}}),
                json!({"n": n % 10, "items": items}),
            );
            writeln!(lines, "{action}\n{order}").unwrap();
        }
        bulk(&server, lines).await;
    }
    let mut gone = String::new();
    for n in (0..2 * DOCS).filter(|n| n % 10 == 3) {
        writeln!(gone, "{}", json!({"delete": {"_id": n.to_string()}})).unwrap();
    }
    bulk(&server, gone).await;
    server
}

async fn bulk(server: &AppServer, lines: String) {
    let answer = server
        .post("/orders/_bulk?refresh=true")
        .content_type("application/x-ndjson")
        .bytes(lines.into())
        .await;
    assert_eq!(answer.json::<Value>()["errors"], false);
}

#[tokio::test]
async fn objects_of_every_document_are_counted_over_blocks_segments_and_shards() {
    let server = orders().await;
    let documents =
        json!({"out": {"reverse_nested": {}, "aggs": {"n": {"cardinality": {"field": "n"}}}}});
    let first = json!({"term": {"items.k": "a"}});
    let of_one =
        json!({"composite": {"sources": [{"p": {"terms": {"field": "items.p"}}}], "size": 1}});
    let body = json!({"size": 0, "aggs": {"in": {"nested": {"path": "items"}, "aggs": {
        "k": {"terms": {"field": "items.k"}, "aggs": {"p": {"sum": {"field": "items.p"}}, "out": documents["out"]}},
        "a": {"filter": first, "aggs": {"out": documents["out"], "p": of_one}},
        "split": {"filters": {"filters": [first], "other_bucket": true}},
    }}}});

    let answer = server.post("/orders/_search").json(&body).await;

    answer.assert_status_ok();
    let found = &answer.json::<Value>()["aggregations"]["in"];
    let out = json!({"doc_count": 4500, "n": {"value": 9}});
    assert_eq!(found["doc_count"], 13_500);
    assert_eq!(
        found["k"]["buckets"],
        json!([
            {"key": "a", "doc_count": 9000, "p": {"value": 13_500.0}, "out": out},
            // One order in ten is gone, all of them with a `b` for 3.
            {"key": "b", "doc_count": 4500, "p": {"value": 8_500.0}, "out": out},
        ])
    );
    assert_eq!(found["a"]["doc_count"], 9000);
    assert_eq!(found["a"]["out"], out);
    assert_eq!(
        found["a"]["p"],
        json!({"after_key": {"p": 1}, "buckets": [{"key": {"p": 1}, "doc_count": 4500}]})
    );
    let split = json!([{"doc_count": 9000}, {"doc_count": 4500}]);
    assert_eq!(found["split"]["buckets"], split);
}

/// `reverse_nested` with nothing inside it still counts the objects between.
#[tokio::test]
async fn objects_between_are_counted_without_an_aggregation_on_them() {
    let server = server();
    let mapping = json!({"mappings": {"properties": {"items": {"type": "nested", "properties": {
        "parts": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
    }}}}});
    server
        .put("/orders")
        .json(&mapping)
        .await
        .assert_status_ok();
    let order = json!({"items": [
        {"parts": [{"k": "a"}, {"k": "b"}, {"k": "c"}]}, {"parts": [{"k": "a"}]}, {"parts": []},
    ]});
    let created = server.put("/orders/_doc/1?refresh=true").json(&order).await;
    created.assert_status(StatusCode::CREATED);
    let body = json!({"aggs": {"parts": {"nested": {"path": "items.parts"}, "aggs": {
        "items": {"reverse_nested": {"path": "items"}},
    }}}});

    let answer = server.post("/orders/_search").json(&body).await;

    answer.assert_status_ok();
    let parts = json!({"doc_count": 4, "items": {"doc_count": 2}});
    assert_eq!(answer.json::<Value>()["aggregations"]["parts"], parts);
}

#[rstest]
#[case::top_hits(json!({"x": {"top_hits": {}}}), "[top_hits] under [nested] is not supported by Edgewit")]
#[case::deeper_top_hits(
    json!({"k": {"filter": {"match_all": {}}, "aggs": {"x": {"top_hits": {}}}}}),
    "[top_hits] under [nested] is not supported by Edgewit"
)]
#[case::back_to_deeper_objects(
    json!({"x": {"reverse_nested": {"path": "items.parts"}}}),
    "[reverse_nested] path [items.parts] does not lead from the objects at [items]"
)]
#[case::the_same_objects_again(
    json!({"x": {"nested": {"path": "items"}}}),
    "[nested] path [items] does not lead from the objects at [items]"
)]
#[tokio::test]
async fn what_objects_cannot_do_is_refused(#[case] subs: Value, #[case] reason: &str) {
    let server = server();
    let mapping = json!({"mappings": {"properties": {"items": {"type": "nested", "properties": {
        "k": {"type": "keyword"}, "parts": {"type": "nested"},
    }}}}});
    server
        .put("/orders")
        .json(&mapping)
        .await
        .assert_status_ok();
    let body = json!({"aggs": {"in": {"nested": {"path": "items"}, "aggs": subs}}});

    let answer = server.post("/orders/_search").json(&body).await;

    answer.assert_status(StatusCode::BAD_REQUEST);
    let error = answer.json::<Value>();
    assert_eq!(error["error"]["root_cause"][0]["reason"], reason, "{error}");
}
