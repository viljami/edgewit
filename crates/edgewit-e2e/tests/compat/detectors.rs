//! `_plugins/_anomaly_detection`: detectors, which learn what is usual in an index and say what is not.
//! <https://docs.opensearch.org/3.10/observing-your-data/ad/api/>

use std::{
    fmt::Write as _,
    time::{Duration, Instant},
};

use edgewit_testkit_snapshot::redacting;
use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};
use tokio::time::sleep;

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

mod refused;

const API: &str = "/_plugins/_anomaly_detection/detectors";

/// 2026-01-01T00:00:00Z.
const START: i64 = 1_767_225_600_000;
const MINUTE: i64 = 60_000;

/// How long the plugin may need for its indices.
const PATIENCE: Duration = Duration::from_secs(20);

/// The minutes with a reading, and the one of them that is odd.
const MINUTES: i64 = 300;
const ODD: i64 = 200;

/// A fresh index with a reading each minute, refreshed: up and down between 8 and 12, and once 100.
async fn readings(prefix: &str) -> String {
    let name = unique_name(prefix);
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "t": {"type": "date"}, "v": {"type": "double"}, "host": {"type": "keyword"}, "x": {"type": "text"},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let mut lines = String::new();
    for at in 0..MINUTES {
        let value = match at % 4 {
            _ if at == ODD => 100,
            0 => 8,
            2 => 12,
            _ => 10,
        };
        let reading = json!({"t": START + at * MINUTE + 1000, "v": value, "host": "a", "x": "x"});
        writeln!(lines, "{{\"index\":{{}}}}\n{reading}").expect("a line");
    }
    let written = ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    assert_eq!(written["errors"], false, "{written}");
    name
}

/// A detector of `index`, named like it, with `changes`, where a `null` takes a field away.
fn detector(index: &str, changes: &Value) -> String {
    let mut detector = json!({
        "name": index,
        "description": "readings",
        "time_field": "t",
        "indices": [index],
        "feature_attributes": [{
            "feature_name": "v", "feature_enabled": true, "aggregation_query": {"v": {"avg": {"field": "v"}}}
        }],
        "detection_interval": {"period": {"interval": 1, "unit": "Minutes"}},
    });
    for (name, value) in changes.as_object().expect("changes") {
        if value.is_null() {
            detector.as_object_mut().expect("fields").remove(name);
        } else {
            detector[name] = value.clone();
        }
    }
    detector.to_string()
}

/// [`call`], again while the answer is a 500: OpenSearch gives one while other tests have it make the indices of the plugin.
async fn patient(method: &str, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    let started = Instant::now();
    loop {
        let (status, answer) = call(method, path, body).await;
        if status != StatusCode::INTERNAL_SERVER_ERROR || started.elapsed() > PATIENCE {
            return (status, answer);
        }
        sleep(Duration::from_millis(200)).await;
    }
}

/// [`patient`], asserting the status: the body.
async fn done(method: &str, path: &str, body: Option<&str>) -> Value {
    let (status, answer) = patient(method, path, body).await;
    assert_eq!(status, StatusCode::OK, "{method} {path} -> {answer}");
    answer
}

async fn create(index: &str, changes: &Value) -> Value {
    let (status, made) = patient("POST", API, Some(&detector(index, changes))).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");
    made
}

fn id(made: &Value) -> &str {
    made["_id"].as_str().expect("an id")
}

#[rstest]
#[case::with_what_was_left_out("detector_of_one_series", json!({}))]
#[case::with_everything("detector_of_many_series", json!({
    "window_delay": {"period": {"interval": 2, "unit": "Minutes"}},
    "category_field": ["host"], "shingle_size": 4, "history": 50, "recency_emphasis": 100,
    "imputation_option": {"method": "FIXED_VALUES", "default_fill": [{"feature_name": "v", "data": 3}]},
    "rules": [{"action": "IGNORE_ANOMALY", "conditions": [
        {"feature_name": "v", "threshold_type": "ACTUAL_OVER_EXPECTED_MARGIN", "operator": "LTE", "value": 2}
    ]}],
}))]
#[tokio::test]
async fn a_detector_is_stored_with_all_it_does(#[case] name: &str, #[case] changes: Value) {
    let index = readings("detector-stored").await;
    let mut made = create(&index, &changes).await;
    let path = format!("{API}/{}", id(&made));

    let mut read = done("GET", &path, None).await;

    let gone = done("DELETE", &path, None).await;
    assert_eq!(gone["result"], "deleted", "{gone}");
    delete_index_quietly(&index).await;
    for answer in [&mut made, &mut read] {
        let feature = &mut answer["anomaly_detector"]["feature_attributes"][0];
        assert!(feature["feature_id"].is_string(), "{feature}");
        // The name of the index differs in each run.
        for place in ["name", "indices"] {
            answer["anomaly_detector"][place] = json!("the index");
        }
    }
    assert_eq!(made["anomaly_detector"], read["anomaly_detector"]);
    redacting(&[
        "._id",
        "._seq_no",
        ".anomaly_detector.last_update_time",
        ".anomaly_detector.feature_attributes[].feature_id",
    ])
    .bind(|| assert_json_snapshot!(name, read));
    let missing = refused("GET", &path, None).await;
    assert_eq!(
        (missing.0, missing.2),
        (404, format!("Can't find config with id: {}", id(&read)))
    );
}

#[tokio::test]
async fn a_look_at_old_documents_finds_the_odd_one() {
    let index = readings("detector-past").await;
    let made = create(&index, &json!({})).await;
    let path = format!("{API}/{}", id(&made));
    let range = json!({"start_time": START, "end_time": START + MINUTES * MINUTE}).to_string();

    let started = done("POST", &format!("{path}/_start"), Some(&range)).await;

    let mut task = Value::Null;
    for _ in 0..240 {
        task = done("GET", &format!("{path}?task=true"), None).await["historical_analysis_task"]
            .take();
        if task["state"] == "FINISHED" || task["state"] == "FAILED" {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    assert_eq!(
        (&task["state"], &task["task_id"]),
        (&json!("FINISHED"), &started["_id"]),
        "{task}"
    );
    let search = json!({"query": {"bool": {"filter": [
        {"term": {"task_id": task["task_id"]}}, {"range": {"anomaly_grade": {"gt": 0}}}
    ]}}});
    // The index of the results may not be ready yet.
    let (path_of_results, search) = (format!("{API}/results/_search"), search.to_string());
    let mut found = Value::Null;
    for _ in 0..60 {
        (_, found) = call("POST", &path_of_results, Some(&search)).await;
        if found["hits"]["hits"][0].is_object() {
            break;
        }
        sleep(Duration::from_millis(500)).await;
    }
    done("DELETE", &path, None).await;
    delete_index_quietly(&index).await;
    let hits = found["hits"]["hits"].as_array().expect("hits");
    let end = START + (ODD + 1) * MINUTE;
    let ends: Vec<&Value> = hits
        .iter()
        .map(|hit| &hit["_source"]["data_end_time"])
        .collect();
    assert_eq!(ends, [&json!(end)], "{found}");
    let data = &hits[0]["_source"]["feature_data"][0];
    assert_eq!(
        (&data["feature_name"], &data["data"]),
        (&json!("v"), &json!(100.0))
    );
}

#[tokio::test]
async fn a_detector_is_turned_on_and_off() {
    let index = readings("detector-job").await;
    let made = create(&index, &json!({})).await;
    let path = format!("{API}/{}", id(&made));
    let same = json!({"_id": id(&made)});

    assert_eq!(done("POST", &format!("{path}/_start"), None).await, same);

    let again = refused("POST", &format!("{path}/_start"), None).await;
    let reason = format!("Anomaly detector job is already running: {}", id(&made));
    // An error with the status of a success, in OpenSearch too.
    assert_eq!((again.0, again.2), (200, reason));
    assert_eq!(done("POST", &format!("{path}/_stop"), None).await, same);
    let again = refused("POST", &format!("{path}/_stop"), None).await;
    assert_eq!(
        (again.0, again.2),
        (200, format!("job is already stopped: {}", id(&made)))
    );
    let shown = done("GET", &format!("{path}?job=true"), None).await;
    done("DELETE", &path, None).await;
    delete_index_quietly(&index).await;
    let job = &shown["anomaly_detector_job"];
    assert_eq!(
        (&job["enabled"], &job["type"]),
        (&json!(false), &json!("AD")),
        "{job}"
    );
    assert_eq!(job["schedule"]["interval"]["period"], 1);
}

#[rstest]
#[case::that_is_fine(json!({}), json!({}))]
#[case::with_a_bad_name(json!({"name": "a b"}), json!({"detector": {"name": {
    "message": "Valid characters for name are a-z, A-Z, 0-9, -(hyphen), _(underscore) and .(period)"
}}}))]
#[tokio::test]
async fn a_detector_can_be_checked_before_it_is_made(
    #[case] changes: Value,
    #[case] expected: Value,
) {
    let index = readings("detector-checked").await;
    let body = detector(&index, &changes);
    let found = done("POST", &format!("{API}/_validate/detector"), Some(&body)).await;
    delete_index_quietly(&index).await;
    assert_eq!(found, expected);
}

#[tokio::test]
async fn a_name_is_taken_once() {
    let index = readings("detector-name").await;
    let made = create(&index, &json!({})).await;
    let matched = done("GET", &format!("{API}/match?name={index}"), None).await;
    let twice = refused("POST", API, Some(&detector(&index, &json!({})))).await;
    done("DELETE", &format!("{API}/{}", id(&made)), None).await;
    delete_index_quietly(&index).await;
    assert_eq!(matched, json!({"match": true, "count": 0}));
    let reason = format!(
        "Cannot create anomaly detector with name [{index}] as it's already used by another detector"
    );
    assert_eq!(twice.2, reason);
}
