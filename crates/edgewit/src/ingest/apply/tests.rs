//! Pipelines on writes, through the router.

use axum::http::StatusCode;
use axum_test::TestServer;
use serde_json::{Value, json};

use crate::ingest::tests::server;

async fn pipeline(server: &TestServer, id: &str, processors: Value) {
    server
        .put(&format!("/_ingest/pipeline/{id}"))
        .json(&json!({"processors": processors}))
        .await
        .assert_status_ok();
}

async fn create(server: &TestServer, indices: &[&str]) {
    for index in indices {
        server.put(&format!("/{index}")).await.assert_status_ok();
    }
}

async fn source(server: &TestServer, index: &str, id: &str) -> Value {
    server
        .get(&format!("/{index}/_doc/{id}"))
        .await
        .json::<Value>()["_source"]
        .clone()
}

#[tokio::test]
async fn the_pipeline_parameter_changes_drops_or_fails_a_document() {
    let (server, _dir) = server();
    pipeline(&server, "upper", json!([{"uppercase": {"field": "a"}}])).await;
    pipeline(&server, "drop", json!([{"drop": {}}])).await;
    pipeline(&server, "fail", json!([{"fail": {"message": "bad {{a}}"}}])).await;
    create(&server, &["logs"]).await;

    server
        .put("/logs/_doc/1?pipeline=upper")
        .json(&json!({"a": "x"}))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(source(&server, "logs", "1").await, json!({"a": "X"}));

    let dropped = server
        .put("/logs/_doc/2?pipeline=drop")
        .json(&json!({"a": "x"}))
        .await;
    dropped.assert_status_ok();
    dropped.assert_json(
        &json!({"_index": "logs", "_id": "2", "_version": -3, "result": "noop",
                                "_shards": {"total": 0, "successful": 0, "failed": 0}}),
    );
    server
        .get("/logs/_doc/2")
        .await
        .assert_status(StatusCode::NOT_FOUND);

    let failed = server
        .put("/logs/_doc/3?pipeline=fail")
        .json(&json!({"a": 1}))
        .await;
    failed.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        failed.json::<Value>()["error"]["type"],
        "fail_processor_exception"
    );
    assert_eq!(failed.json::<Value>()["error"]["reason"], "bad 1");

    let missing = server
        .put("/logs/_doc/4?pipeline=nope")
        .json(&json!({"a": 1}))
        .await;
    missing.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        missing.json::<Value>()["error"]["reason"],
        "pipeline with id [nope] does not exist"
    );
}

#[tokio::test]
async fn a_pipeline_may_move_a_document_and_name_its_id() {
    let (server, _dir) = server();
    pipeline(
        &server,
        "route",
        json!([
            {"set": {"field": "_index", "value": "other"}},
            {"set": {"field": "_id", "value": "x{{a}}"}}
        ]),
    )
    .await;
    create(&server, &["logs", "other"]).await;
    let moved = server
        .post("/logs/_doc?pipeline=route")
        .json(&json!({"a": 1}))
        .await;
    moved.assert_status(StatusCode::CREATED);
    assert_eq!(moved.json::<Value>()["_index"], "other");
    assert_eq!(moved.json::<Value>()["_id"], "x1");
    assert_eq!(source(&server, "other", "x1").await, json!({"a": 1}));
}

#[tokio::test]
async fn default_and_final_pipelines_run_unless_none_is_asked_for() {
    let (server, _dir) = server();
    pipeline(
        &server,
        "first",
        json!([{"set": {"field": "first", "value": true}}]),
    )
    .await;
    pipeline(
        &server,
        "last",
        json!([{"set": {"field": "last", "value": true}}]),
    )
    .await;
    pipeline(
        &server,
        "away",
        json!([{"set": {"field": "_index", "value": "elsewhere"}}]),
    )
    .await;
    server
        .put("/logs")
        .json(&json!({"settings": {"index.default_pipeline": "first", "index.final_pipeline": "last"}}))
        .await
        .assert_status_ok();
    let settings = server.get("/logs/_settings").await.json::<Value>();
    assert_eq!(
        settings["logs"]["settings"]["index"]["default_pipeline"],
        "first"
    );

    server
        .put("/logs/_doc/1")
        .json(&json!({}))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(
        source(&server, "logs", "1").await,
        json!({"first": true, "last": true})
    );
    server
        .put("/logs/_doc/2?pipeline=_none")
        .json(&json!({}))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(source(&server, "logs", "2").await, json!({"last": true}));

    server
        .put("/logs/_settings")
        .json(&json!({"index.final_pipeline": "away"}))
        .await
        .assert_status_ok();
    let moved = server.put("/logs/_doc/3").json(&json!({})).await;
    moved.assert_status(StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(
        moved.json::<Value>()["error"]["reason"],
        "FINAL pipeline [away] can't change the target index"
    );
}

#[tokio::test]
async fn bulk_items_keep_their_order_through_pipelines() {
    let (server, _dir) = server();
    pipeline(&server, "drop", json!([{"drop": {}}])).await;
    pipeline(&server, "fail", json!([{"fail": {"message": "bad"}}])).await;
    pipeline(
        &server,
        "tag",
        json!([{"set": {"field": "tagged", "value": true}}]),
    )
    .await;
    create(&server, &["logs"]).await;
    let lines = [
        json!({"index": {"_index": "logs", "_id": "1", "pipeline": "drop"}}),
        json!({"a": 1}),
        json!({"index": {"_index": "logs", "_id": "2", "pipeline": "fail"}}),
        json!({"a": 1}),
        json!({"create": {"_index": "logs", "_id": "3"}}),
        json!({"a": 1}),
        json!({"index": {"_index": "logs", "_id": "4", "pipeline": "nope"}}),
        json!({"a": 1}),
        json!({"delete": {"_index": "logs", "_id": "5"}}),
    ];
    let body = lines
        .iter()
        .map(ToString::to_string)
        .collect::<Vec<_>>()
        .join("\n")
        + "\n";
    let answer = server
        .post("/_bulk?pipeline=tag&refresh=true")
        .content_type("application/x-ndjson")
        .text(body)
        .await
        .json::<Value>();
    assert_eq!(answer["errors"], true);
    assert!(answer["ingest_took"].is_u64());
    let statuses: Vec<(String, Value)> = answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|item| {
            item.as_object()?
                .iter()
                .next()
                .map(|(action, item)| (action.clone(), item["status"].clone()))
        })
        .collect();
    assert_eq!(
        statuses,
        [
            ("index".to_owned(), json!(200)),
            ("index".to_owned(), json!(500)),
            ("create".to_owned(), json!(201)),
            ("index".to_owned(), json!(400)),
            ("delete".to_owned(), json!(404)),
        ]
    );
    assert_eq!(answer["items"][0]["index"]["result"], "noop");
    assert_eq!(
        source(&server, "logs", "3").await,
        json!({"a": 1, "tagged": true})
    );
}

#[tokio::test]
async fn date_index_name_writes_to_the_resolved_index() {
    let (server, _dir) = server();
    pipeline(
        &server,
        "monthly",
        json!([{"date_index_name": {"field": "at", "index_name_prefix": "logs-", "date_rounding": "M"}}]),
    )
    .await;
    create(&server, &["logs-2026-12-01"]).await;
    server
        .put("/logs/_doc/1?pipeline=monthly")
        .json(&json!({"at": "2026-12-19T10:30:00.000Z"}))
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(
        source(&server, "logs-2026-12-01", "1").await,
        json!({"at": "2026-12-19T10:30:00.000Z"})
    );
}

#[tokio::test]
async fn reindex_runs_the_dest_pipeline_and_counts_a_dropped_copy_as_updated() {
    let (server, _dir) = server();
    pipeline(
        &server,
        "mark",
        json!([{"set": {"field": "seen", "value": true}}]),
    )
    .await;
    pipeline(&server, "drop", json!([{"drop": {}}])).await;
    create(&server, &["src", "marked", "dropped"]).await;
    for n in 1..=2 {
        server
            .put(&format!("/src/_doc/{n}?refresh=true"))
            .json(&json!({"n": n}))
            .await
            .assert_status(StatusCode::CREATED);
    }
    let reindex = |dest: &str, pipeline: &str| json!({"source": {"index": "src"}, "dest": {"index": dest, "pipeline": pipeline}});
    let counters = |answer: &Value| {
        let pick = |name: &str| answer[name].clone();
        json!([pick("created"), pick("updated"), pick("failures")])
    };

    let marked = server
        .post("/_reindex?refresh=true")
        .json(&reindex("marked", "mark"))
        .await;
    marked.assert_status_ok();
    assert_eq!(counters(&marked.json()), json!([2, 0, []]));
    assert_eq!(
        source(&server, "marked", "2").await,
        json!({"n": 2, "seen": true})
    );

    let dropped = server
        .post("/_reindex?refresh=true")
        .json(&reindex("dropped", "drop"))
        .await;
    dropped.assert_status_ok();
    assert_eq!(counters(&dropped.json()), json!([0, 2, []]));
    server
        .get("/dropped/_doc/1")
        .await
        .assert_status(StatusCode::NOT_FOUND);

    let refused = server
        .post("/_reindex")
        .json(&json!({"source": {"index": "src"}, "dest": {"index": "marked", "pipeline": 5}}))
        .await;
    refused.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(
        refused.json::<Value>()["error"]["caused_by"]["reason"],
        "[dest] pipeline doesn't support values of type: VALUE_NUMBER"
    );
}

mod stages;
