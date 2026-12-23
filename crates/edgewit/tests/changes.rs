//! `GET /_edgewit/{index}/_changes` (ADR 0074): the operations of an index since a cursor, so another system can
//! follow it. The in-process server has no refresh schedule: a write is visible once the test refreshes.

mod common;

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

/// Creates `name` with `shards` shards and the documents `ids`, each `{"n": <its position>}`, then refreshes.
async fn index_with(server: &AppServer, name: &str, shards: u32, ids: &[&str]) {
    server
        .put(&format!("/{name}"))
        .json(&json!({"settings": {"number_of_shards": shards}}))
        .await
        .assert_status_ok();
    for (n, id) in ids.iter().enumerate() {
        server
            .put(&format!("/{name}/_doc/{id}"))
            .json(&json!({"n": n}))
            .await
            .assert_status(StatusCode::CREATED);
    }
    refresh(server, name).await;
}

async fn refresh(server: &AppServer, name: &str) {
    server
        .post(&format!("/{name}/_refresh"))
        .await
        .assert_status_ok();
}

async fn changes(server: &AppServer, path: &str) -> Value {
    let answer = server.get(path).await;
    answer.assert_status_ok();
    answer.json()
}

/// Each change as `(op, _id, _seq_no)`.
fn ops(answer: &Value) -> Vec<(String, String, u64)> {
    answer["changes"]
        .as_array()
        .expect("changes")
        .iter()
        .map(|change| {
            (
                change["op"].as_str().expect("op").to_owned(),
                change["_id"].as_str().expect("_id").to_owned(),
                change["_seq_no"].as_u64().expect("_seq_no"),
            )
        })
        .collect()
}

fn op(kind: &str, id: &str, seq_no: u64) -> (String, String, u64) {
    (kind.to_owned(), id.to_owned(), seq_no)
}

#[rstest]
#[tokio::test]
async fn a_read_from_the_start_lists_every_document_in_seq_no_order(server: AppServer) {
    index_with(&server, "logs", 1, &["a", "b", "c"]).await;

    let answer = changes(&server, "/_edgewit/logs/_changes").await;

    assert_eq!(answer["_index"], "logs", "{answer}");
    assert_eq!(answer["next"], "3", "{answer}");
    assert_eq!(
        answer["changes"][1],
        json!({"_shard": 0, "_seq_no": 1, "_id": "b", "_version": 1, "op": "index", "_source": {"n": 1}})
    );
    assert_eq!(
        ops(&answer),
        vec![
            op("index", "a", 0),
            op("index", "b", 1),
            op("index", "c", 2)
        ]
    );
}

#[rstest]
#[tokio::test]
async fn a_read_from_next_lists_only_what_changed_since_with_deletes(server: AppServer) {
    index_with(&server, "logs", 1, &["a", "b", "c"]).await;
    let first = changes(&server, "/_edgewit/logs/_changes").await;
    server
        .put("/logs/_doc/b")
        .json(&json!({"n": 10}))
        .await
        .assert_status_ok();
    server.delete("/logs/_doc/a").await.assert_status_ok();
    refresh(&server, "logs").await;

    let next = first["next"].as_str().expect("next");
    let answer = changes(&server, &format!("/_edgewit/logs/_changes?since={next}")).await;

    assert_eq!(
        ops(&answer),
        vec![op("index", "b", 3), op("delete", "a", 4)]
    );
    assert_eq!(
        answer["changes"][1],
        json!({"_shard": 0, "_seq_no": 4, "_id": "a", "_version": 2, "op": "delete"})
    );
    assert_eq!(answer["changes"][0]["_source"], json!({"n": 10}));
    assert_eq!(answer["next"], "5", "{answer}");
    let again = changes(&server, "/_edgewit/logs/_changes?since=5").await;
    assert_eq!(again["changes"], json!([]), "{again}");
    assert_eq!(again["next"], "5", "{again}");
}

#[rstest]
#[tokio::test]
async fn a_document_written_several_times_appears_once_at_its_last_write(server: AppServer) {
    index_with(&server, "logs", 1, &["a", "b"]).await;
    for n in 1..=3 {
        server
            .put("/logs/_doc/a")
            .json(&json!({"n": n * 100}))
            .await
            .assert_status_ok();
    }
    refresh(&server, "logs").await;

    let answer = changes(&server, "/_edgewit/logs/_changes").await;

    assert_eq!(ops(&answer), vec![op("index", "b", 1), op("index", "a", 4)]);
    assert_eq!(answer["changes"][1]["_version"], 4, "{answer}");
    assert_eq!(answer["changes"][1]["_source"], json!({"n": 300}));
}

#[rstest]
#[case::written_again(&[("delete", "a"), ("put", "a")], ("index", "a", 3))]
#[case::deleted_twice(&[("delete", "a"), ("put", "a"), ("delete", "a")], ("delete", "a", 4))]
#[tokio::test]
async fn a_deleted_document_appears_once_at_its_last_operation(
    server: AppServer,
    #[case] operations: &[(&str, &str)],
    #[case] (kind, id, seq_no): (&str, &str, u64),
) {
    index_with(&server, "logs", 1, &["a", "b"]).await;
    for (operation, id) in operations {
        let path = format!("/logs/_doc/{id}");
        match *operation {
            "delete" => server.delete(&path).await,
            _ => server.put(&path).json(&json!({"n": 9})).await,
        };
    }
    refresh(&server, "logs").await;

    let answer = changes(&server, "/_edgewit/logs/_changes").await;

    assert_eq!(
        ops(&answer),
        vec![op("index", "b", 1), op(kind, id, seq_no)]
    );
}

#[rstest]
#[tokio::test]
async fn writes_appear_once_a_refresh_makes_them_visible(server: AppServer) {
    index_with(&server, "logs", 1, &["a"]).await;
    server
        .put("/logs/_doc/b")
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
    server.delete("/logs/_doc/a").await.assert_status_ok();

    let before = changes(&server, "/_edgewit/logs/_changes?since=1").await;
    assert_eq!(before["changes"], json!([]), "{before}");
    assert_eq!(before["next"], "1", "{before}");
    let pending = changes(&server, "/_edgewit/logs/_changes?since=3").await;
    assert_eq!(pending["changes"], json!([]), "{pending}");
    assert_eq!(pending["next"], "3", "{pending}");

    refresh(&server, "logs").await;
    let after = changes(&server, "/_edgewit/logs/_changes?since=1").await;
    assert_eq!(ops(&after), vec![op("index", "b", 1), op("delete", "a", 2)]);
    assert_eq!(after["next"], "3", "{after}");
}

#[rstest]
#[tokio::test]
async fn size_pages_through_with_a_horizon_until_caught_up(server: AppServer) {
    index_with(&server, "logs", 1, &["a", "b", "c", "d", "e"]).await;

    let first = changes(&server, "/_edgewit/logs/_changes?size=2").await;
    assert_eq!(ops(&first), vec![op("index", "a", 0), op("index", "b", 1)]);
    assert_eq!(first["next"], "2~5", "{first}");
    let second = changes(&server, "/_edgewit/logs/_changes?size=2&since=2~5").await;
    assert_eq!(ops(&second), vec![op("index", "c", 2), op("index", "d", 3)]);
    assert_eq!(second["next"], "4~5", "{second}");
    let last = changes(&server, "/_edgewit/logs/_changes?size=2&since=4~5").await;
    assert_eq!(ops(&last), vec![op("index", "e", 4)]);
    assert_eq!(last["next"], "5", "{last}");
}

#[rstest]
#[tokio::test]
async fn source_false_leaves_out_the_documents(server: AppServer) {
    index_with(&server, "logs", 1, &["a"]).await;

    let answer = changes(&server, "/_edgewit/logs/_changes?_source=false").await;

    assert_eq!(
        answer["changes"],
        json!([{"_shard": 0, "_seq_no": 0, "_id": "a", "_version": 1, "op": "index"}])
    );
}

#[rstest]
#[tokio::test]
async fn every_shard_has_its_own_position(server: AppServer) {
    let ids: Vec<String> = (0..20).map(|n| format!("doc-{n}")).collect();
    let ids: Vec<&str> = ids.iter().map(String::as_str).collect();
    index_with(&server, "logs", 3, &ids).await;

    let answer = changes(&server, "/_edgewit/logs/_changes").await;
    let all = answer["changes"].as_array().expect("changes");
    assert_eq!(all.len(), 20, "{answer}");
    let mut counts = [0_u64; 3];
    let mut keys = Vec::new();
    for change in all {
        let shard = change["_shard"].as_u64().expect("_shard");
        keys.push((change["_seq_no"].as_u64().expect("_seq_no"), shard));
        counts[usize::try_from(shard).expect("shard")] += 1;
    }
    assert!(keys.is_sorted(), "{answer}");
    let next = counts.map(|count| count.to_string()).join(",");
    assert_eq!(answer["next"], next, "{answer}");

    let again = changes(&server, &format!("/_edgewit/logs/_changes?since={next}")).await;
    assert_eq!(again["changes"], json!([]), "{again}");
    assert_eq!(again["next"], next, "{again}");
}

#[rstest]
#[tokio::test]
async fn an_alias_of_one_index_reads_that_index(server: AppServer) {
    index_with(&server, "logs-1", 1, &["a"]).await;
    server
        .post("/_aliases")
        .json(&json!({"actions": [{"add": {"index": "logs-1", "alias": "logs"}}]}))
        .await
        .assert_status_ok();

    let answer = changes(&server, "/_edgewit/logs/_changes").await;

    assert_eq!(answer["_index"], "logs-1", "{answer}");
    assert_eq!(ops(&answer), vec![op("index", "a", 0)]);
}

#[rstest]
#[case::size_zero("size=0")]
#[case::size_too_big("size=10001")]
#[case::size_not_a_number("size=many")]
#[case::since_not_a_number("since=abc")]
#[case::since_with_too_many_shards("since=1,2")]
#[case::since_with_a_bad_horizon("since=1~x")]
#[case::source_not_a_boolean("_source=maybe")]
#[case::unknown_parameter("from=1")]
#[case::past_the_shard("since=4")]
#[tokio::test]
async fn a_bad_parameter_is_a_400(server: AppServer, #[case] query: &str) {
    index_with(&server, "logs", 1, &["a", "b", "c"]).await;

    let answer = server
        .get(&format!("/_edgewit/logs/_changes?{query}"))
        .expect_failure()
        .await;

    answer.assert_status(StatusCode::BAD_REQUEST);
    let body: Value = answer.json();
    assert!(body["error"]["type"].is_string(), "{body}");
}

#[rstest]
#[tokio::test]
async fn a_missing_index_is_a_404(server: AppServer) {
    let answer = server
        .get("/_edgewit/nothing/_changes")
        .expect_failure()
        .await;

    answer.assert_status(StatusCode::NOT_FOUND);
    let body: Value = answer.json();
    assert_eq!(body["error"]["type"], "index_not_found_exception", "{body}");
}

/// Writes `count` documents in one `_bulk`, then deletes them all in another, and refreshes.
async fn write_and_delete(server: &AppServer, count: usize) {
    let lines = |lines: Vec<Value>| -> String {
        lines.iter().map(|line| line.to_string() + "\n").collect()
    };
    let writes = lines(
        (0..count)
            .flat_map(|n| [json!({"index": {"_id": format!("d{n}")}}), json!({"n": n})])
            .collect(),
    );
    let deletes = lines(
        (0..count)
            .map(|n| json!({"delete": {"_id": format!("d{n}")}}))
            .collect(),
    );
    for body in [writes, deletes] {
        let answer: Value = server
            .post("/logs/_bulk")
            .content_type("application/x-ndjson")
            .text(body)
            .await
            .json();
        assert_eq!(answer["errors"], false);
    }
    refresh(server, "logs").await;
}

#[rstest]
#[tokio::test]
async fn a_position_whose_deletes_are_forgotten_is_a_410_and_zero_still_works(server: AppServer) {
    index_with(&server, "logs", 1, &["kept"]).await;
    // 10,001 deletes: the shard keeps the last 10,000 (ADR 0052), so the first one, at `_seq_no` 10,002, is gone.
    write_and_delete(&server, 10_001).await;

    let answer = server
        .get("/_edgewit/logs/_changes?since=1")
        .expect_failure()
        .await;
    answer.assert_status(StatusCode::GONE);
    let body: Value = answer.json();
    assert_eq!(body["error"]["type"], "changes_expired_exception", "{body}");
    assert_eq!(body["status"], 410, "{body}");

    let fresh = changes(&server, "/_edgewit/logs/_changes?_source=false&size=10000").await;
    let fresh_ops = ops(&fresh);
    assert_eq!(fresh_ops.first(), Some(&op("index", "kept", 0)));
    assert_eq!(fresh_ops.last(), Some(&op("delete", "d9999", 20_001)));
    assert_eq!(
        fresh_ops.len(),
        10_000,
        "the document and the first kept deletes"
    );
    assert_eq!(fresh["next"], "20002~20003", "{}", fresh["next"]);
    let kept = changes(&server, "/_edgewit/logs/_changes?since=10003&size=1").await;
    assert_eq!(ops(&kept), vec![op("delete", "d1", 10_003)]);
}

#[rstest]
#[tokio::test]
async fn a_paged_first_read_needs_only_the_deletes_after_its_first_page(server: AppServer) {
    index_with(&server, "logs", 1, &["a", "b"]).await;
    let first = changes(&server, "/_edgewit/logs/_changes?size=1").await;
    assert_eq!(first["next"], "1~2", "{first}");
    write_and_delete(&server, 10_001).await;

    let answer = server
        .get("/_edgewit/logs/_changes?since=1~2")
        .expect_failure()
        .await;

    answer.assert_status(StatusCode::GONE);
}
