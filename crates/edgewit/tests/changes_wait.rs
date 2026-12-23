//! `GET /_edgewit/{index}/_changes?wait_for_changes=true` (ADR 0164): a read that finds nothing answers when there is a
//! change, or without one after `timeout`. The in-process server has no refresh schedule: the test refreshes.

mod common;

use std::time::{Duration, Instant};

use axum::http::StatusCode;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

async fn write(server: &AppServer, id: &str) {
    server
        .put(&format!("/logs/_doc/{id}?refresh=true"))
        .json(&json!({"n": 1}))
        .await
        .assert_status(StatusCode::CREATED);
}

#[rstest]
#[tokio::test]
async fn a_waiting_read_answers_when_a_change_is_visible(server: AppServer) {
    write(&server, "a").await;

    let read = async {
        let path = "/_edgewit/logs/_changes?since=1&wait_for_changes=true";
        let answer: Value = server.get(path).await.json();
        (answer, Instant::now())
    };
    let change = async {
        tokio::time::sleep(Duration::from_millis(500)).await;
        let before = Instant::now();
        write(&server, "b").await;
        before
    };
    let ((answer, answered), written) = tokio::join!(read, change);

    assert!(answered >= written, "answered before there was a change");
    assert_eq!(answer["changes"][0]["_id"], "b", "{answer}");
    assert_eq!(answer["next"], "2", "{answer}");
}

#[rstest]
#[case::changes("since=0&wait_for_changes=true", 1)]
#[case::no_wait("since=1&wait_for_changes=false", 0)]
#[case::by_default("since=1", 0)]
#[tokio::test]
async fn a_read_with_changes_or_that_does_not_wait_answers_at_once(
    server: AppServer,
    #[case] query: &str,
    #[case] count: usize,
) {
    write(&server, "a").await;

    let read = server.get(&format!("/_edgewit/logs/_changes?{query}"));
    let answer: Value = tokio::time::timeout(Duration::from_secs(10), read)
        .await
        .expect("does not wait")
        .json();

    assert_eq!(
        answer["changes"].as_array().map(Vec::len),
        Some(count),
        "{answer}"
    );
}

#[rstest]
#[tokio::test]
async fn a_waiting_read_answers_without_changes_after_its_timeout(server: AppServer) {
    write(&server, "a").await;
    let started = Instant::now();

    let answer: Value = server
        .get("/_edgewit/logs/_changes?since=1&wait_for_changes=true&timeout=700ms")
        .await
        .json();

    assert!(started.elapsed() >= Duration::from_millis(700));
    assert_eq!(answer["changes"], json!([]), "{answer}");
    assert_eq!(answer["next"], "1", "{answer}");
}

#[rstest]
#[case::without_waiting(
    "timeout=1s",
    "[timeout] is how long [wait_for_changes=true] waits, which is not set"
)]
#[case::too_long(
    "wait_for_changes=true&timeout=301s",
    "[timeout] must be at most [5m], but was [301s]"
)]
#[case::forever(
    "wait_for_changes=true&timeout=-1",
    "[timeout] must be at most [5m], but was [-1]"
)]
#[case::no_unit(
    "wait_for_changes=true&timeout=5",
    "failed to parse setting [timeout] with value [5] as a time value: unit is missing or unrecognized"
)]
#[tokio::test]
async fn a_timeout_that_cannot_be_kept_is_refused(
    server: AppServer,
    #[case] query: &str,
    #[case] reason: &str,
) {
    write(&server, "a").await;

    let refused = server
        .get(&format!("/_edgewit/logs/_changes?{query}"))
        .await;

    refused.assert_status(StatusCode::BAD_REQUEST);
    let answer: Value = refused.json();
    assert_eq!(answer["error"]["reason"], reason, "{answer}");
}

#[rstest]
#[tokio::test]
async fn the_longest_timeout_is_accepted(server: AppServer) {
    write(&server, "a").await;

    server
        .get("/_edgewit/logs/_changes?wait_for_changes=true&timeout=5m")
        .await
        .assert_status_ok();
}
