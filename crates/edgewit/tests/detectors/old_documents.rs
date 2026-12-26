//! Detectors that look at old documents once.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::app::{API, App, ends};

/// A second in 2025, which can be divided by 4.
const START: i64 = 1_750_000_000;

fn anomalies() -> Value {
    json!({"range": {"anomaly_grade": {"gt": 0}}})
}

#[tokio::test(flavor = "multi_thread")]
async fn the_odd_reading_is_the_anomaly() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 300, &[START + 200]).await;
    let id = app.detect(&json!({})).await;

    let task = app.look_back(&id, START..START + 300).await;

    assert_eq!(
        (&task["state"], &task["task_progress"]),
        (&json!("FINISHED"), &json!(1.0))
    );
    let found = app.results(anomalies()).await;
    assert_eq!(ends(&found), [START + 201]);
    assert_eq!(found[0]["feature_data"][0]["data"], 98.0);
    assert_eq!(
        (&found[0]["detector_id"], &found[0]["task_id"]),
        (&json!(id), &task["task_id"])
    );
    // It says something of each interval once it knows enough.
    let all = app.results(json!({"match_all": {}})).await;
    let last = START + 300;
    assert!(all.len() > 250, "{}", all.len());
    let first = last + 1 - i64::try_from(all.len()).expect("a small number");
    assert_eq!(ends(&all), (first..=last).collect::<Vec<_>>());
}

#[tokio::test(flavor = "multi_thread")]
async fn each_entity_is_looked_at_by_itself() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 200, &[START + 150]).await;
    app.measure("b", START..START + 200, &[]).await;
    // Too few to learn from: the others go on.
    app.measure("c", START..START + 5, &[]).await;
    let id = app.detect(&json!({"category_field": ["host"]})).await;

    let task = app.look_back(&id, START..START + 200).await;

    assert_eq!(task["state"], "FINISHED", "{task}");
    let mut count = Vec::new();
    for host in ["a", "b", "c"] {
        let entity =
            json!({"nested": {"path": "entity", "query": {"term": {"entity.value": host}}}});
        count.push(app.results(entity).await.len());
    }
    assert!(
        count[0] > 150 && count[0] == count[1] && count[2] == 0,
        "{count:?}"
    );
    let top = format!("POST {API}/{id}/results/_topAnomalies?historical=true");
    let times = json!({"start_time_ms": START * 1000, "end_time_ms": (START + 1000) * 1000});
    let top = app.ok(&top, Some(times)).await;
    assert_eq!(top["buckets"][0]["key"], json!({"host": "a"}));
    assert_eq!(
        (
            top["buckets"].as_array().map(Vec::len),
            &top["buckets"][0]["doc_count"]
        ),
        (Some(1), &json!(1))
    );
}

#[rstest]
#[case::no_documents(START + 5000, "There is no data in the detection date range")]
#[case::few_documents(START + 280, "There is not enough data to train model")]
#[tokio::test(flavor = "multi_thread")]
async fn a_look_at_too_little_fails_and_says_why(#[case] start: i64, #[case] reason: &str) {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 300, &[]).await;
    let id = app.detect(&json!({})).await;

    let task = app.look_back(&id, start..start + 1000).await;

    assert_eq!(
        (&task["state"], &task["error"]),
        (&json!("FAILED"), &json!(reason))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn results_go_to_the_index_that_the_detector_names() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 200, &[START + 150]).await;
    let own = "opensearch-ad-plugin-result-own";
    let id = app.detect(&json!({"result_index": own})).await;

    let task = app.look_back(&id, START..START + 200).await;

    assert_eq!(task["state"], "FINISHED", "{task}");
    assert_eq!(
        app.results(json!({"match_all": {}})).await,
        Vec::<Value>::new()
    );
    app.ok(&format!("POST /{own}/_refresh"), None).await;
    let search = format!("POST {API}/results/_search/{own}?only_query_custom_result_index=true");
    let found = app.ok(&search, Some(json!({"query": anomalies()}))).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    assert!(
        found["hits"]["hits"][0]["_index"]
            .to_string()
            .contains(&format!("{own}-history-"))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn a_preview_says_what_a_detector_would_and_stores_nothing() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 200, &[START + 150]).await;
    let body = json!({
        "period_start": START * 1000, "period_end": (START + 200) * 1000, "detector": crate::app::detector(&json!({}))
    });

    let shown = app.ok(&format!("POST {API}/_preview"), Some(body)).await;

    let results = shown["anomaly_result"].as_array().expect("results").clone();
    let odd: Vec<Value> = results
        .iter()
        .filter(|result| result["anomaly_grade"].as_f64() > Some(0.0))
        .cloned()
        .collect();
    assert_eq!((results.len(), ends(&odd)), (200, vec![START + 151]));
    assert_eq!(
        app.results(json!({"match_all": {}})).await,
        Vec::<Value>::new()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn results_can_be_deleted() {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    app.measure("a", START..START + 200, &[START + 150]).await;
    let id = app.detect(&json!({})).await;
    app.look_back(&id, START..START + 200).await;
    assert_eq!(app.results(anomalies()).await.len(), 1);
    let delete = format!("DELETE {API}/results");

    let gone = app.ok(&delete, Some(json!({"query": anomalies()}))).await;

    assert_eq!(
        (&gone["deleted"], app.results(anomalies()).await.len()),
        (&json!(1), 0)
    );
    let (status, _) = app.call(&delete, Some(json!({}))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
