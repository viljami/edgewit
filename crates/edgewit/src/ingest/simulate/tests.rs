//! `_simulate` through the router.

use axum::http::StatusCode;
use serde_json::{Value, json};

use crate::ingest::tests::server;

/// The documents' sources and errors, without the timestamps.
fn sources(answer: &Value) -> Vec<Value> {
    answer["docs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|doc| {
            if doc.is_null() {
                return Value::Null;
            }
            doc.get("doc").map_or_else(
                || doc["error"]["reason"].clone(),
                |doc| doc["_source"].clone(),
            )
        })
        .collect()
}

#[tokio::test]
async fn an_inline_pipeline_runs_on_each_document() {
    let (server, _dir) = server();
    let answer = server
        .post("/_ingest/pipeline/_simulate")
        .json(&json!({
            "pipeline": {"processors": [{"uppercase": {"field": "a"}}]},
            "docs": [{"_index": "logs", "_id": "7", "_source": {"a": "x"}}, {"_source": {"a": 5}}]
        }))
        .await
        .json::<Value>();
    assert_eq!(
        sources(&answer),
        [
            json!({"a": "X"}),
            json!("field [a] of type [java.lang.Integer] cannot be cast to [java.lang.String]")
        ]
    );
    let doc = &answer["docs"][0]["doc"];
    assert_eq!((&doc["_index"], &doc["_id"]), (&json!("logs"), &json!("7")));
    assert!(doc["_ingest"]["timestamp"].is_string());
    assert!(doc["_ingest"].get("pipeline").is_none());
    assert_eq!(
        answer["docs"][1]["error"]["type"],
        "illegal_argument_exception"
    );
}

#[tokio::test]
async fn a_stored_pipeline_runs_verbose_with_each_processors_result() {
    let (server, _dir) = server();
    server
        .put("/_ingest/pipeline/up")
        .json(&json!({"processors": [
            {"uppercase": {"field": "a", "tag": "t1", "on_failure": [{"set": {"field": "err", "value": "{{_ingest.on_failure_message}}"}}]}},
            {"drop": {}}
        ]}))
        .await
        .assert_status_ok();
    let answer = server
        .post("/_ingest/pipeline/up/_simulate?verbose=true")
        .json(&json!({"docs": [{"_source": {"a": 5}}]}))
        .await
        .json::<Value>();
    let results = &answer["docs"][0]["processor_results"];
    assert_eq!(results[0]["processor_type"], "uppercase");
    assert_eq!(results[0]["status"], "error");
    assert_eq!(results[0]["tag"], "t1");
    assert_eq!(results[0]["error"]["type"], "illegal_argument_exception");
    assert_eq!(results[1]["status"], "success");
    assert_eq!(results[1]["doc"]["_ingest"]["pipeline"], "up");
    assert_eq!(
        results[1]["doc"]["_ingest"]["on_failure_processor_type"],
        "uppercase"
    );
    assert_eq!(
        results[2],
        json!({"processor_type": "drop", "status": "dropped"})
    );

    let plain = server
        .post("/_ingest/pipeline/up/_simulate")
        .json(&json!({"docs": [{"_source": {"a": "x"}}]}))
        .await
        .json::<Value>();
    assert_eq!(plain, json!({"docs": [null]}));
}

#[tokio::test]
async fn simulate_refuses_a_missing_pipeline_and_bad_docs() {
    let (server, _dir) = server();
    let reason = |body: Value| body["error"]["reason"].clone();
    let missing = server
        .post("/_ingest/pipeline/nope/_simulate")
        .json(&json!({"docs": [{"_source": {}}]}))
        .await;
    missing.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(reason(missing.json()), "pipeline [nope] does not exist");
    let inline = json!({"processors": []});
    for (body, expected) in [
        (
            json!({"pipeline": inline, "docs": []}),
            "must specify at least one document in [docs]",
        ),
        (
            json!({"pipeline": inline}),
            "[docs] required property is missing",
        ),
        (
            json!({"pipeline": inline, "docs": [{"a": 1}]}),
            "[_source] required property is missing",
        ),
        (
            json!({"docs": [{"_source": {}}]}),
            "[pipeline] required property is missing",
        ),
    ] {
        let answer = server.post("/_ingest/pipeline/_simulate").json(&body).await;
        answer.assert_status(StatusCode::BAD_REQUEST);
        assert_eq!(reason(answer.json()), expected);
    }
}
