//! Detectors that watch documents come in.

use std::time::Duration;

use axum::http::StatusCode;
use edgewit::detectors::Detectors;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::runtime::Runtime;

use crate::app::{API, App, ends, now};

/// For how many seconds before now there are readings, and for how many after.
const PAST: i64 = 100;
const FUTURE: i64 = 120;

/// Turns the detector `id` on.
async fn watch(app: &App, id: &str) {
    app.ok(&format!("POST {API}/{id}/_start"), None).await;
}

fn all() -> Value {
    json!({"match_all": {}})
}

/// Waits until there are `count` results, and answers them.
async fn until_results(app: &App, query: Value, count: usize) -> Vec<Value> {
    for _ in 0..300 {
        let found = app.results(query.clone()).await;
        if found.len() >= count {
            return found;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("there are too few results: {:?}", app.results(query).await);
}

/// Waits until the models of `count` series are kept.
async fn until_models(app: &App, count: u64) {
    let search = "GET /.opendistro-anomaly-checkpoints/_search";
    let refresh = "POST /.opendistro-anomaly-checkpoints/_refresh";
    for _ in 0..300 {
        app.ok(refresh, None).await;
        if app.ok(search, None).await["hits"]["total"]["value"] == count {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("there are not {count} models");
}

/// That `results` say something of each second between the first and the last once.
fn assert_without_a_gap(results: &[Value]) {
    let ends = ends(results);
    let (first, last) = (ends[0], ends[ends.len() - 1]);
    assert_eq!(ends, (first..=last).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_learns_from_the_past_and_finds_what_is_odd_now() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    let begin = now() / 1000;
    let odd = begin + 6;
    app.measure("a", begin - PAST..begin + FUTURE, &[odd]).await;
    let id = app.detect(&json!({})).await;

    watch(&app, &id).await;

    let odd_ones = json!({"range": {"anomaly_grade": {"gt": 0.5}}});
    let found = until_results(&app, odd_ones, 1).await;
    // The intervals begin when the detector does, somewhere within a second.
    assert!(
        (odd..=odd + 2).contains(&ends(&found)[0]),
        "{odd}: {found:?}"
    );
    let task = app
        .ok(&format!("GET {API}/{id}?task=true&job=true"), None)
        .await;
    assert_eq!(
        (
            &task["realtime_task"]["state"],
            &task["anomaly_detector_job"]["enabled"]
        ),
        (&json!("RUNNING"), &json!(true))
    );
}

/// A node with a detector that watches, until it said something of an interval after its start.
async fn watch_for_a_while(data: &TempDir) {
    let app = App::start(data).await;
    let begin = now() / 1000;
    app.measure("a", begin - PAST..begin + FUTURE, &[]).await;
    let id = app.detect(&json!({})).await;
    watch(&app, &id).await;
    let new = json!({"range": {"data_end_time": {"gte": now()}}});
    until_results(&app, new, 1).await;
}

#[test]
fn a_detector_goes_on_after_a_restart_with_what_it_missed() {
    let data = tempfile::tempdir().expect("a directory");
    // The job lives as long as its runtime.
    let first = Runtime::new().expect("a runtime");
    first.block_on(watch_for_a_while(&data));
    first.shutdown_timeout(Duration::from_secs(20));
    std::thread::sleep(Duration::from_secs(3));

    let second = Runtime::new().expect("a runtime");
    second.block_on(async {
        let since = now();
        let app = App::start_with(data.path(), Detectors::new());
        let new = json!({"range": {"data_end_time": {"gte": since}}});
        until_results(&app, new, 2).await;
        let results = app.results(all()).await;
        assert!(ends(&results)[0] < since / 1000 - 3);
        assert_without_a_gap(&results);
    });
    second.shutdown_timeout(Duration::from_secs(20));
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_that_is_turned_off_says_nothing_more() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    let begin = now() / 1000;
    app.measure("a", begin - PAST..begin + FUTURE, &[]).await;
    let id = app.detect(&json!({})).await;
    watch(&app, &id).await;
    until_results(&app, all(), 2).await;
    let (status, refusal) = app.call(&format!("DELETE {API}/{id}"), None).await;
    assert_eq!(
        (status, &refusal["error"]["reason"]),
        (
            StatusCode::BAD_REQUEST,
            &json!(format!("Job is running: {id}"))
        )
    );

    app.ok(&format!("POST {API}/{id}/_stop"), None).await;

    // The look at hand may still end.
    tokio::time::sleep(Duration::from_secs(2)).await;
    let count = app.results(all()).await.len();
    tokio::time::sleep(Duration::from_secs(3)).await;
    assert_eq!(app.results(all()).await.len(), count);
    let shown = app
        .ok(&format!("GET {API}/{id}?task=true&job=true"), None)
        .await;
    assert_eq!(
        (
            &shown["realtime_task"]["state"],
            &shown["anomaly_detector_job"]["enabled"]
        ),
        (&json!("STOPPED"), &json!(false))
    );

    // It is not relearned: what it knew is there for the next start, and gone with the detector.
    until_models(&app, 1).await;
    app.ok(&format!("DELETE {API}/{id}"), None).await;
    until_models(&app, 0).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn an_interval_without_documents_is_an_error_or_filled() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    let begin = now() / 1000;
    app.measure("a", begin - PAST..begin, &[]).await;
    let none = app.detect(&json!({"name": "none"})).await;
    let filled = app
        .detect(&json!({"name": "filled", "imputation_option": {"method": "ZERO"}}))
        .await;

    watch(&app, &none).await;
    watch(&app, &filled).await;

    let of = |id: &str, field: &str| json!({"bool": {"filter": [{"term": {"detector_id": id}}, {"exists": {"field": field}}]}});
    let errors = until_results(&app, of(&none, "error"), 1).await;
    assert_eq!(errors[0]["error"], "No data in current detection window");
    let imputed = json!({"nested": {"path": "feature_imputed", "query": {"term": {"feature_imputed.imputed": true}}}});
    let imputed = until_results(&app, imputed, 1).await;
    assert_eq!(
        (
            &imputed[0]["detector_id"],
            &imputed[0]["feature_data"][0]["data"]
        ),
        (&json!(filled), &json!(0.0))
    );
    assert_eq!(app.results(of(&filled, "error")).await, Vec::<Value>::new());
}

#[tokio::test(flavor = "multi_thread")]
async fn entities_that_find_no_memory_are_left_out() {
    let data = tempfile::tempdir().expect("a directory");
    drop(App::start(&data).await);
    // Those of a node with no memory for models at all.
    let app = App::start_with(data.path(), Detectors::default());
    let begin = now() / 1000;
    for host in ["a", "b"] {
        app.measure(host, begin - PAST..begin + FUTURE, &[]).await;
    }
    let id = app.detect(&json!({"category_field": ["host"]})).await;

    watch(&app, &id).await;

    let get = format!("GET {API}/{id}?task=true");
    let shown = app
        .until(&get, None, |found| {
            found["realtime_task"]["error"].is_string()
        })
        .await;
    let reason = "There is no memory for the models of 2 entities, which are left out";
    assert_eq!(shown["realtime_task"]["error"], reason);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_detector_whose_index_is_gone_says_so() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    let begin = now() / 1000;
    app.measure("a", begin - PAST..begin + FUTURE, &[]).await;
    let id = app.detect(&json!({})).await;
    app.ok("DELETE /readings", None).await;

    watch(&app, &id).await;

    let get = format!("GET {API}/{id}?task=true");
    let shown = app
        .until(&get, None, |found| {
            found["realtime_task"]["error"].is_string()
        })
        .await;
    assert_eq!(shown["realtime_task"]["error"], "no such index [readings]");
}
