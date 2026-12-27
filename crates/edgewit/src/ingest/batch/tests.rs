//! Documents that a pipeline splits, through the router.

use axum::http::StatusCode;
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use crate::ingest::tests::server;

/// The pipeline `split`: an element of `events` each, whose `n` must be a number, without those whose
/// `gone` is none.
async fn pipelines(server: &TestServer) {
    for (id, processors) in [
        (
            "split",
            json!([
                {"split_document": {"field": "events", "add_to_root": true, "ignore_missing": true}},
                {"set": {"field": "at", "value": "{{_ingest._split}}"}},
                {"convert": {"field": "n", "type": "long", "ignore_missing": true}},
                {"convert": {"field": "gone", "type": "long", "ignore_missing": true, "on_failure": [{"drop": {}}]}}
            ]),
        ),
        ("mark", json!([{"set": {"field": "marked", "value": true}}])),
    ] {
        let answer = server
            .put(&format!("/_ingest/pipeline/{id}"))
            .json(&json!({"processors": processors}))
            .await;
        assert_eq!(answer.status_code(), StatusCode::OK, "{}", answer.text());
    }
}

async fn get(server: &TestServer, path: &str) -> Value {
    server.get(path).await.json::<Value>()
}

/// The sources in `index`, by id.
async fn sources(server: &TestServer, index: &str) -> Vec<(String, Value)> {
    server.post(&format!("/{index}/_refresh")).await;
    let found = get(server, &format!("/{index}/_search?size=100")).await;
    let hits = found["hits"]["hits"].as_array().cloned();
    let mut sources: Vec<(String, Value)> = hits
        .unwrap_or_default()
        .into_iter()
        .map(|hit| {
            let id = hit["_id"].as_str().unwrap_or_default().to_owned();
            (id, hit["_source"].clone())
        })
        .collect();
    sources.sort_by(|a, b| a.0.cmp(&b.0));
    sources
}

#[tokio::test]
async fn a_document_is_written_as_its_parts() {
    let (server, _dir) = server();
    pipelines(&server).await;
    let body = json!({"host": "a", "events": [{"n": "1"}, {"n": "2"}]});
    let answer = server.put("/logs/_doc/x?pipeline=split").json(&body).await;
    answer.assert_status(StatusCode::CREATED);
    let answer = answer.json::<Value>();
    assert_eq!(answer["_id"], "x-0", "{answer}");
    assert_eq!(answer["result"], "created", "{answer}");
    assert!(answer.get("status").is_none(), "{answer}");
    let parts: Vec<_> = answer["split_into"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| (&part["_id"], &part["status"]))
        .collect();
    assert_eq!(
        parts,
        [(&json!("x-0"), &json!(201)), (&json!("x-1"), &json!(201))]
    );
    let expected = [
        ("x-0".to_owned(), json!({"host": "a", "n": 1, "at": "0"})),
        ("x-1".to_owned(), json!({"host": "a", "n": 2, "at": "1"})),
    ];
    assert_eq!(sources(&server, "logs").await, expected);

    // Sent again, it writes the same documents.
    let again = server.put("/logs/_doc/x?pipeline=split").json(&body).await;
    again.assert_status_ok();
    assert_eq!(again.json::<Value>()["result"], "updated");
    assert_eq!(sources(&server, "logs").await, expected);

    // With op_type create it may not.
    let create = server
        .put("/logs/_create/x?pipeline=split")
        .json(&body)
        .await;
    create.assert_status(StatusCode::CONFLICT);
    let error = &create.json::<Value>()["error"];
    assert_eq!(error["type"], "version_conflict_engine_exception");
    assert_eq!(error["root_cause"][0]["type"], error["type"]);
}

#[tokio::test]
async fn parts_without_an_id_get_one_each() {
    let (server, _dir) = server();
    pipelines(&server).await;
    let answer = server
        .post("/logs/_doc?pipeline=split")
        .json(&json!({"events": [{"n": 1}, {"n": 2}, {"n": 3, "gone": "yes"}]}))
        .await
        .json::<Value>();
    assert_eq!(answer["split_into"].as_array().map(Vec::len), Some(2));
    assert_eq!(sources(&server, "logs").await.len(), 2);
}

#[tokio::test]
async fn a_document_that_ends_up_in_no_part_is_dropped() {
    let (server, _dir) = server();
    pipelines(&server).await;
    for body in [json!({"events": []}), json!({"events": [{"gone": "yes"}]})] {
        let answer = server.put("/logs/_doc/x?pipeline=split").json(&body).await;
        answer.assert_status_ok();
        assert_eq!(answer.json::<Value>()["result"], "noop", "{body}");
    }
}

#[tokio::test]
async fn a_part_that_fails_keeps_the_whole_document_out() {
    let (server, _dir) = server();
    pipelines(&server).await;
    let answer = server
        .put("/logs/_doc/x?pipeline=split")
        .json(&json!({"events": [{"n": 1}, {"n": "many"}]}))
        .await;
    answer.assert_status(StatusCode::BAD_REQUEST);
    let reason = answer.json::<Value>()["error"]["reason"].clone();
    assert_eq!(reason, "unable to convert [many] to long");
    let missing = server.get("/logs").await;
    missing.assert_status(StatusCode::NOT_FOUND);
}

#[rstest]
#[case::condition("if_seq_no=0&if_primary_term=1", json!({"_id": "x", "if_seq_no": 0, "if_primary_term": 1}))]
#[case::version("version=2&version_type=external", json!({"_id": "x", "version": 2, "version_type": "external"}))]
#[tokio::test]
async fn a_conditional_write_cannot_be_split(#[case] url: &str, #[case] line: Value) {
    let (server, _dir) = server();
    pipelines(&server).await;
    let reason = "a document written with [if_seq_no] and [if_primary_term], or with a [version], cannot be split";
    let source = json!({"events": [{"n": 1}]});
    let one = server
        .put(&format!("/logs/_doc/x?pipeline=split&{url}"))
        .json(&source)
        .await;
    one.assert_status(StatusCode::BAD_REQUEST);
    assert_eq!(one.json::<Value>()["error"]["reason"], reason);

    let action = json!({"index": line});
    let many = server
        .post("/logs/_bulk?pipeline=split")
        .text(format!("{action}\n{source}\n"))
        .content_type("application/x-ndjson")
        .await
        .json::<Value>();
    let item = &many["items"][0]["index"];
    assert_eq!(
        (&item["status"], &item["error"]["reason"]),
        (&json!(400), &json!(reason))
    );
}

#[tokio::test]
async fn a_bulk_answers_one_item_for_each_document() {
    let (server, _dir) = server();
    pipelines(&server).await;
    server
        .put("/logs")
        .json(&json!({"mappings": {"properties": {"m": {"type": "long"}}}}))
        .await
        .assert_status_ok();
    let lines = [
        json!({"index": {"_id": "a"}}),
        json!({"events": [{"n": 1}, {"n": 2}]}),
        json!({"index": {"_id": "b"}}),
        json!({"plain": true}),
        json!({"index": {"_id": "c"}}),
        json!({"events": [{"n": "many"}]}),
        json!({"index": {"_id": "d"}}),
        json!({"events": [{"m": 1}, {"m": "no"}, {"m": 3}]}),
        json!({"delete": {"_id": "b"}}),
        json!({"create": {"_id": "e"}}),
        json!({"events": []}),
    ];
    let body = lines.map(|line| line.to_string()).join("\n") + "\n";
    let answer = server
        .post("/logs/_bulk?pipeline=split")
        .text(body)
        .content_type("application/x-ndjson")
        .await
        .json::<Value>();
    assert_eq!(answer["errors"], true, "{answer}");
    let items: Vec<Value> = answer["items"]
        .as_array()
        .into_iter()
        .flatten()
        .flat_map(|item| item.as_object().into_iter().flatten())
        .map(|(action, item)| {
            let parts = item["split_into"].as_array();
            let parts =
                parts.map(|parts| parts.iter().map(|part| &part["status"]).collect::<Vec<_>>());
            json!([action, item["_id"], item["status"], parts])
        })
        .collect();
    assert_eq!(
        items,
        [
            json!(["index", "a-0", 201, [201, 201]]),
            json!(["index", "b", 201, null]),
            json!(["index", "c", 400, null]),
            json!(["index", "d-1", 400, [201, 400, 201]]),
            json!(["delete", "b", 200, null]),
            json!(["create", "e", 200, null]),
        ]
    );
    let ids: Vec<String> = sources(&server, "logs")
        .await
        .into_iter()
        .map(|(id, _)| id)
        .collect();
    assert_eq!(ids, ["a-0", "a-1", "d-0", "d-2"]);
}

#[tokio::test]
async fn the_final_pipeline_runs_on_every_part_and_reindex_splits_too() {
    let (server, _dir) = server();
    pipelines(&server).await;
    server
        .put("/logs")
        .json(&json!({"settings": {"default_pipeline": "split", "final_pipeline": "mark"}}))
        .await
        .assert_status_ok();
    let source = json!({"events": [{"n": 1}, {"n": 2}]});
    server.put("/raw/_doc/r?refresh=true").json(&source).await;
    let answer = server
        .post("/_reindex")
        .json(&json!({"source": {"index": "raw"}, "dest": {"index": "logs"}}))
        .await;
    answer.assert_status_ok();
    let answer = answer.json::<Value>();
    assert_eq!(
        (&answer["total"], &answer["created"]),
        (&json!(1), &json!(1)),
        "{answer}"
    );
    let part = |n: i64, at: &str| json!({"n": n, "at": at, "marked": true});
    assert_eq!(
        sources(&server, "logs").await,
        [
            ("r-0".to_owned(), part(1, "0")),
            ("r-1".to_owned(), part(2, "1"))
        ]
    );
}

#[tokio::test]
async fn simulate_shows_an_entry_for_each_part() {
    let (server, _dir) = server();
    pipelines(&server).await;
    let answer = server
        .post("/_ingest/pipeline/split/_simulate")
        .json(&json!({"docs": [
            {"_id": "x", "_source": {"events": [{"n": 1}, {"n": 2}]}},
            {"_id": "y", "_source": {"n": 3}}
        ]}))
        .await
        .json::<Value>();
    let docs: Vec<_> = answer["docs"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| (&entry["doc"]["_id"], &entry["doc"]["_source"]["n"]))
        .collect();
    let expected = [json!(["x-0", 1]), json!(["x-1", 2]), json!(["y", 3])];
    let expected: Vec<_> = expected.iter().map(|pair| (&pair[0], &pair[1])).collect();
    assert_eq!(docs, expected, "{answer}");
}
