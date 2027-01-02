//! Forecasters: one that is tried once, one that goes on, and what is said of both.

use axum::http::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::app::{App, detector, now};

const API: &str = "/_plugins/_forecast/forecasters";
/// For how many seconds before now there are readings, and for how many after.
const PAST: i64 = 100;
const FUTURE: i64 = 120;

/// A forecaster of the average of `v`, with `more` fields.
fn forecaster(more: &Value) -> Value {
    let mut made = detector(&json!({"horizon": 4, "history": 40}));
    let interval = made
        .as_object_mut()
        .and_then(|made| made.remove("detection_interval"));
    made["forecast_interval"] = interval.expect("an interval");
    for (name, value) in more.as_object().expect("fields") {
        made[name] = value.clone();
    }
    made
}

/// A node with readings of `hosts`.
async fn app(data: &tempfile::TempDir, hosts: &[&str]) -> App {
    let app = App::start(data).await;
    let begin = now() / 1000;
    for host in hosts {
        app.measure(host, begin - PAST..begin + FUTURE, &[]).await;
    }
    app
}

/// Makes a forecaster and answers its id.
async fn made(app: &App, more: &Value) -> String {
    let made = app.ok(&format!("POST {API}"), Some(forecaster(more))).await;
    made["_id"].as_str().expect("an id").to_owned()
}

/// Tries the forecaster `id` once. Its task at the end.
async fn tried(app: &App, id: &str) -> Value {
    let begun = app.ok(&format!("POST {API}/{id}/_run_once"), None).await;
    let get = format!("GET {API}/{id}?task=true");
    let is_done = |found: &Value| {
        let task = &found["run_once_task"];
        task["task_id"] == begun["task_id"] && task["state"] != "INIT_TEST"
    };
    app.until(&get, None, is_done).await["run_once_task"].take()
}

/// The documents about the forecaster `id` that `more` matches, the last interval first.
async fn results(app: &App, id: &str, more: Value) -> Vec<Value> {
    let (_, _) = app
        .call("POST /opensearch-forecast-result*/_refresh", None)
        .await;
    let query = json!({"bool": {"filter": [{"term": {"forecaster_id": id}}, more]}});
    let sort = json!([{"data_end_time": "desc"}, {"horizon_index": {"order": "asc"}}]);
    let body = json!({"size": 1000, "query": query, "sort": sort});
    let search = "POST /opensearch-forecast-result*/_search";
    let (_, mut found) = app.call(search, Some(body)).await;
    let hits = found["hits"]["hits"].as_array_mut().map(std::mem::take);
    let hits = hits.unwrap_or_default().into_iter();
    hits.map(|mut hit| hit["_source"].take()).collect()
}

fn forecasts() -> Value {
    json!({"exists": {"field": "horizon_index"}})
}

#[tokio::test(flavor = "multi_thread")]
async fn a_trial_says_what_comes_after_the_rows_it_knows() {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let id = made(&app, &json!({})).await;

    let task = tried(&app, &id).await;

    assert_eq!(
        (&task["state"], &task["task_type"]),
        (
            &json!("TEST_COMPLETE"),
            &json!("RUN_ONCE_FORECAST_SINGLE_STREAM")
        )
    );
    let found = results(&app, &id, forecasts()).await;
    let last = &found[..4];
    let ahead: Vec<_> = last.iter().map(|one| &one["horizon_index"]).collect();
    assert_eq!(ahead, [1, 2, 3, 4]);
    for one in last {
        let number = |field: &str| one[field].as_f64().expect("a number");
        let (low, value, high) = (
            number("forecast_lower_bound"),
            number("forecast_value"),
            number("forecast_upper_bound"),
        );
        assert!(low <= value && value <= high, "{one}");
        assert!((6.0..=14.0).contains(&value), "{one}");
        let begins = &one["forecast_data_start_time"];
        let ahead = one["horizon_index"].as_i64().expect("a number") - 1;
        let end = one["data_end_time"].as_i64().expect("a time");
        assert_eq!(begins, &json!(end + ahead * 1000));
        assert_eq!(one["task_id"], task["task_id"]);
    }
    // And each row as it was.
    let actual = json!({"exists": {"field": "data_quality"}});
    let rows = results(
        &app,
        &id,
        json!({"bool": {"filter": [actual], "must_not": [forecasts()]}}),
    );
    assert_eq!(rows.await.len(), 41);
}

#[rstest]
#[case::an_average("avg", "INIT_TEST_FAILED")]
#[case::a_sum("sum", "TEST_COMPLETE")]
#[tokio::test(flavor = "multi_thread")]
async fn nothing_has_a_sum_but_no_average(#[case] kind: &str, #[case] state: &str) {
    let data = tempfile::tempdir().expect("a directory");
    let app = App::start(&data).await;
    let begin = now() / 1000;
    app.measure("a", begin - 300..begin - 299, &[]).await;
    let feature = json!({"feature_name": "v", "feature_enabled": true, "aggregation_query": {"v": {kind: {"field": "v"}}}});
    let id = made(&app, &json!({"feature_attributes": [feature]})).await;

    let task = tried(&app, &id).await;

    assert_eq!(task["state"], state);
    let error = task["error"].as_str().unwrap_or_default();
    let is_missing = error.starts_with("No data in current window between");
    assert_eq!(is_missing, state == "INIT_TEST_FAILED", "{task}");
    let found = results(&app, &id, forecasts()).await;
    assert!(found.iter().all(|one| one["forecast_value"] == 0.0));
    assert_eq!(found.is_empty(), is_missing);
}

#[tokio::test(flavor = "multi_thread")]
async fn a_forecaster_goes_on_until_it_is_stopped() {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let id = made(
        &app,
        &json!({"result_index": "opensearch-forecast-result-own"}),
    )
    .await;
    let start = format!("POST {API}/{id}/_start");

    app.ok(&start, None).await;

    let get = format!("GET {API}/{id}?task=true&job=true");
    let runs = |found: &Value| found["realtime_task"]["state"] == "RUNNING";
    let shown = app.until(&get, None, runs).await;
    assert_eq!(shown["forecaster_job"]["enabled"], true);
    let since = json!({"range": {"data_end_time": {"gte": now()}}});
    while results(&app, &id, since.clone()).await.len() < 5 {
        tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    }
    let (status, refusal) = app.call(&format!("POST {API}/{id}/_run_once"), None).await;
    let reason = format!("Cannot run once {id} when real time job is running.");
    assert_eq!(
        (status, &refusal["error"]["reason"]),
        (StatusCode::CONFLICT, &json!(reason))
    );
    let profile = app
        .ok(&format!("GET {API}/{id}/_profile?_all=true"), None)
        .await;
    assert_eq!(
        (&profile["state"], &profile["model_count"]),
        (&json!("RUNNING"), &json!(1))
    );

    app.ok(&format!("POST {API}/{id}/_stop"), None).await;

    let stopped = |found: &Value| found["realtime_task"]["state"] == "INACTIVE_STOPPED";
    let shown = app.until(&get, None, stopped).await;
    assert_eq!(shown["forecaster_job"]["enabled"], false);
    app.ok(&format!("DELETE {API}/{id}"), None).await;
    let (status, _) = app.call(&get, None).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test(flavor = "multi_thread")]
async fn the_series_that_will_be_highest_are_found() {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let begin = now() / 1000;
    // Far more at each second.
    let odd: Vec<_> = (begin - PAST..begin + FUTURE).collect();
    app.measure("b", begin - PAST..begin + FUTURE, &odd).await;
    let id = made(&app, &json!({"category_field": ["host"]})).await;
    let task = tried(&app, &id).await;
    assert_eq!(task["state"], "TEST_COMPLETE");
    let last = &results(&app, &id, forecasts()).await[0]["data_end_time"];

    let body = json!({
        "split_by": "host", "forecast_from": last, "run_once": true, "task_id": task["task_id"],
        "filter_by": "BUILD_IN_QUERY", "build_in_query": "MAX_VALUE_WITHIN_THE_HORIZON"
    });
    let found = app
        .ok(
            &format!("POST {API}/{id}/results/_topForecasts"),
            Some(body),
        )
        .await;

    let buckets = found["buckets"].as_array().expect("a list");
    let hosts: Vec<_> = buckets
        .iter()
        .map(|bucket| &bucket["key"]["host"])
        .collect();
    assert_eq!(hosts, ["b", "a"]);
    let most = |at: usize| buckets[at]["MAX_VALUE_WITHIN_THE_HORIZON"].as_f64();
    assert!(most(0) > Some(90.0) && most(1) < Some(20.0), "{found}");
}

#[tokio::test(flavor = "multi_thread")]
async fn forecasters_are_found_counted_and_kept_apart_from_detectors() {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let id = made(&app, &json!({"name": "f"})).await;
    let detector = app.detect(&json!({"name": "d"})).await;

    let count = app.ok(&format!("GET {API}/count"), None).await;
    assert_eq!(count, json!({"count": 1, "match": false}));
    let same = app.ok(&format!("GET {API}/match?name=f"), None).await;
    assert_eq!(same, json!({"count": 0, "match": true}));
    let all = json!({"query": {"match_all": {}}});
    let found = app.ok(&format!("POST {API}/_search"), Some(all)).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    assert_eq!(found["hits"]["hits"][0]["_id"], *id);
    for request in [
        format!("GET {API}/{detector}"),
        format!("GET {}/{id}", crate::app::API),
        format!("POST {API}/{detector}/_start"),
        format!("DELETE {}/{id}", crate::app::API),
    ] {
        let (status, answer) = app.call(&request, None).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{request}: {answer}");
    }
    let stats = app.ok("GET /_plugins/_forecast/stats", None).await;
    assert_eq!(
        (&stats["forecaster_count"], &stats["hc_forecaster_count"]),
        (&json!(1), &json!(0))
    );
}

#[rstest]
#[case::no_body("POST", "/forecasters/_search", json!(null), "parse_exception", "request body or source parameter is required")]
#[case::not_there("GET", "/forecasters/zz", json!(null), "status_exception", "Can't find config with id: zz")]
#[case::never_made("POST", "/forecasters/zz/_run_once", json!(null), "status_exception", "Failed to run once forecaster zz")]
#[case::a_part("GET", "/forecasters/{id}/_profile/zz", json!(null), "status_exception", "profiles to collect are missing or invalid")]
#[case::top("POST", "/forecasters/{id}/results/_topForecasts", json!({"split_by": "host"}), "action_request_validation_exception", "Validation Failed: 1: Must set filter_by;")]
#[tokio::test(flavor = "multi_thread")]
async fn what_cannot_be_done_is_refused(
    #[case] method: &str,
    #[case] path: &str,
    #[case] body: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let id = made(&app, &json!({})).await;
    let request = format!("{method} /_plugins/_forecast{}", path.replace("{id}", &id));
    let (status, answer) = app.call(&request, (!body.is_null()).then_some(body)).await;
    assert!(!status.is_success());
    let error = &answer["error"];
    assert_eq!(
        (&error["type"], &error["reason"]),
        (&json!(kind), &json!(reason))
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn suggestions_suit_the_documents() {
    let data = tempfile::tempdir().expect("a directory");
    let app = app(&data, &["a"]).await;
    let old = forecaster(&json!({"indices": ["nope"]}));
    let refused = app.ok(&format!("POST {API}/_validate"), Some(old)).await;
    let reason = json!({"forecaster": {"indices": {"message": "index does not exist"}}});
    assert_eq!(refused, reason);
    let suggest = format!("POST {API}/_suggest/horizon");
    let suggested = app.ok(&suggest, Some(forecaster(&json!({})))).await;
    assert_eq!(suggested, json!({"horizon": 12}));
    let unknown = format!("POST {API}/_suggest/zz");
    let (status, refusal) = app.call(&unknown, Some(forecaster(&json!({})))).await;
    let reason = "Validation Failed: 1: The given suggest type doesn't exist;";
    assert_eq!(
        (status, &refusal["error"]["reason"]),
        (StatusCode::BAD_REQUEST, &json!(reason))
    );
}
