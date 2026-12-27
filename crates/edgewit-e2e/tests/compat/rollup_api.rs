//! Index rollup jobs (`_plugins/_rollup`) as OpenSearch 3.10.1 answers them (T-142, ADR 0013).
//! <https://docs.opensearch.org/3.10/im-plugin/index-rollups/rollup-api/>

use std::time::Duration;

use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

use crate::index::{delete_index_quietly, put_index, unique_name};
use edgewit_e2e::base_url;

/// 2025-01-01T00:00:00Z.
const T0: i64 = 1_735_689_600_000;
const HOUR: i64 = 3_600_000;

async fn call(method: Method, path: &str, body: Option<&Value>) -> (StatusCode, Value) {
    let mut request = Client::new().request(method, format!("{}{path}", base_url()));
    if let Some(body) = body {
        request = request.json(body);
    }
    let response = request.send().await.unwrap();
    (response.status(), response.json().await.unwrap())
}

/// A job that rolls `source` up hourly by sensor `s`, with every metric of `v`, run every `unit`.
fn job(source: &str, target: &str, unit: &str) -> Value {
    json!({"rollup": {
        "source_index": source, "target_index": target, "description": "hourly",
        "schedule": {"interval": {"period": 1, "unit": unit, "start_time": T0}}, "page_size": 7,
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}, {"terms": {"source_field": "s"}}],
        "metrics": [{"source_field": "v", "metrics": [{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}]}]
    }})
}

fn jobs(id: &str) -> String {
    format!("/_plugins/_rollup/jobs/{id}")
}

fn status_exception(reason: &str) -> (StatusCode, Value) {
    let error = json!({"type": "status_exception", "reason": reason});
    (
        StatusCode::NOT_FOUND,
        json!({"error": {"root_cause": [error.clone()], "type": "status_exception", "reason": reason}, "status": 404}),
    )
}

#[tokio::test]
async fn rollup_jobs_are_created_read_stopped_started_and_deleted() {
    let id = unique_name("rollup-job");
    let path = jobs(&id);
    let body = job("rollup-nowhere", "rollup-nowhere-h", "Minutes");
    let (status, created) = call(Method::PUT, &path, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(
        (
            &created["_id"],
            &created["_version"],
            &created["_primary_term"]
        ),
        (&json!(id), &json!(1), &json!(1))
    );
    let rollup = &created["rollup"];
    assert_eq!(rollup["rollup_id"], json!(id));
    assert_eq!(rollup["enabled"], true);
    assert_eq!(rollup["continuous"], false);
    assert_eq!(rollup["page_size"], 7);
    assert_eq!(
        rollup["schedule"]["interval"],
        json!({"start_time": T0, "period": 1, "unit": "Minutes", "schedule_delay": 0})
    );
    assert_eq!(
        rollup["dimensions"][0],
        json!({"date_histogram": {"fixed_interval": "1h", "source_field": "t", "target_field": "t", "timezone": "UTC", "format": null}})
    );
    assert_eq!(
        rollup["dimensions"][1],
        json!({"terms": {"source_field": "s", "target_field": "s"}})
    );
    assert_eq!(
        rollup["metrics"][0]["metrics"],
        json!([{"min": {}}, {"max": {}}, {"avg": {}}, {"sum": {}}, {"value_count": {}}])
    );

    let (status, conflict) = call(Method::PUT, &path, Some(&body)).await;
    assert_eq!(status, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(
        conflict["error"]["type"],
        "version_conflict_engine_exception"
    );

    let (status, read) = call(Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{read}");
    assert_eq!(
        (&read["_id"], &read["_version"], &read["rollup"]),
        (&created["_id"], &json!(1), rollup)
    );

    let acknowledged = (StatusCode::OK, json!({"acknowledged": true}));
    assert_eq!(
        call(Method::POST, &format!("{path}/_stop"), None).await,
        acknowledged
    );
    let (_, stopped) = call(Method::GET, &path, None).await;
    assert_eq!(
        (
            &stopped["_version"],
            &stopped["rollup"]["enabled"],
            &stopped["rollup"]["enabled_time"]
        ),
        (&json!(2), &json!(false), &Value::Null)
    );
    assert_eq!(
        call(Method::POST, &format!("{path}/_start"), None).await,
        acknowledged
    );
    let (_, started) = call(Method::GET, &path, None).await;
    assert_eq!(
        (&started["_version"], &started["rollup"]["enabled"]),
        (&json!(3), &json!(true))
    );

    let (status, deleted) = call(Method::DELETE, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{deleted}");
    assert_eq!(
        (&deleted["_id"], &deleted["_index"], &deleted["result"]),
        (
            &json!(id),
            &json!(".opendistro-ism-config"),
            &json!("deleted")
        )
    );
    assert_eq!(deleted["_version"], 4);
    assert_eq!(
        call(Method::GET, &path, None).await,
        status_exception("Rollup not found")
    );
}

#[tokio::test]
async fn missing_rollup_jobs_are_404_status_exceptions() {
    // Until the first job is created, OpenSearch has no job index and answers 404 `index_not_found_exception` for
    // `.opendistro-ism-config` instead (ADR 0013); another job makes sure it exists.
    let other = jobs(&unique_name("rollup-other"));
    let body = job("rollup-nowhere", "rollup-nowhere-h", "Minutes");
    let (status, created) = call(Method::PUT, &other, Some(&body)).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let id = unique_name("rollup-missing");
    let path = jobs(&id);
    assert_eq!(
        call(Method::GET, &path, None).await,
        status_exception("Rollup not found")
    );
    assert_eq!(
        call(Method::DELETE, &path, None).await,
        status_exception(&format!("Rollup {id} is not found"))
    );
    for action in ["_start", "_stop"] {
        assert_eq!(
            call(Method::POST, &format!("{path}/{action}"), None).await,
            status_exception("Rollup not found")
        );
    }
    assert_eq!(
        call(Method::GET, &format!("{path}/_explain"), None).await,
        (StatusCode::OK, json!({id: null}))
    );
    call(Method::DELETE, &other, None).await;
}

#[tokio::test]
async fn rollup_jobs_with_a_bad_definition_are_refused() {
    let base = job("rollup-src", "rollup-dst", "Minutes");
    let with = |pointer: &str, value: Value| {
        let mut body = base.clone();
        *body.pointer_mut(pointer).unwrap() = value;
        body
    };
    let without_schedule = {
        let mut body = base.clone();
        body["rollup"].as_object_mut().unwrap().remove("schedule");
        body
    };
    for (body, reason) in [
        (
            with("/rollup/target_index", json!("rollup-src")),
            "Your source and target index cannot be the same",
        ),
        (
            with("/rollup/page_size", json!(0)),
            "Page size must be between 1 and 10,000",
        ),
        (
            with(
                "/rollup/dimensions",
                json!([{"terms": {"source_field": "s"}}]),
            ),
            "Must specify precisely one date histogram dimension",
        ),
        (
            with(
                "/rollup/dimensions/0",
                json!({"date_histogram": {"source_field": "t"}}),
            ),
            "Must specify a fixed or calendar interval",
        ),
        (
            with("/rollup/metrics/0/metrics", json!([{"median": {}}])),
            "Invalid metric type [median] found in metrics",
        ),
        (
            with("/rollup/schedule/interval/unit", json!("Fortnights")),
            "No enum constant java.time.temporal.ChronoUnit.FORTNIGHTS",
        ),
        (without_schedule, "Rollup schedule is null"),
    ] {
        let (status, refusal) =
            call(Method::PUT, &jobs(&unique_name("rollup-bad")), Some(&body)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{reason}: {refusal}");
        assert_eq!(
            refusal["error"]["type"], "illegal_argument_exception",
            "{refusal}"
        );
        assert_eq!(refusal["error"]["reason"], reason);
    }
}

/// Two days of readings from three sensors every 10 minutes, with gaps.
fn readings(index: &str) -> String {
    let mut lines = String::new();
    for step in 0..(2 * 24 * 6) {
        for sensor in 0..3_i64 {
            if (step + sensor) % 7 == 0 {
                continue;
            }
            let value =
                20.0 + f64::from(u32::try_from((step * 13 + sensor * 7) % 100).unwrap()) / 10.0;
            lines.push_str(&json!({"index": {"_index": index}}).to_string());
            lines.push('\n');
            lines.push_str(
                &json!({"t": T0 + step * 600_000, "s": format!("s{sensor}"), "v": value})
                    .to_string(),
            );
            lines.push('\n');
        }
    }
    lines
}

/// Equal, with floats compared to a relative 1e-6: OpenSearch keeps rolled-up `min`, `max` and `sum` as `float`,
/// Edgewit as `double` (ADR 0013).
fn assert_same(expected: &Value, actual: &Value, path: &str) {
    match (expected, actual) {
        (Value::Object(a), Value::Object(b)) => {
            let mut keys: Vec<&String> = a.keys().chain(b.keys()).collect();
            keys.sort();
            keys.dedup();
            for key in keys {
                assert_same(
                    &a[key],
                    b.get(key).unwrap_or(&Value::Null),
                    &format!("{path}.{key}"),
                );
            }
        }
        (Value::Array(a), Value::Array(b)) => {
            assert_eq!(a.len(), b.len(), "{path}");
            for (i, (x, y)) in a.iter().zip(b).enumerate() {
                assert_same(x, y, &format!("{path}[{i}]"));
            }
        }
        (Value::Number(a), Value::Number(b)) if a.is_f64() || b.is_f64() => {
            let (a, b) = (a.as_f64().unwrap(), b.as_f64().unwrap());
            assert!(
                (a - b).abs() <= 1e-6 * a.abs().max(1.0),
                "{path}: {a} != {b}"
            );
        }
        _ => assert_eq!(expected, actual, "{path}"),
    }
}

/// The finished job `id`. OpenSearch says that it has finished a moment before it disables it.
async fn disabled(id: &str) -> Value {
    let mut job = Value::Null;
    for _ in 0..40 {
        job = call(Method::GET, &jobs(id), None).await.1;
        if job["rollup"]["enabled"] == false {
            break;
        }
        tokio::time::sleep(Duration::from_millis(250)).await;
    }
    job
}

#[tokio::test]
async fn a_rollup_index_answers_aggregations_as_its_source_does() {
    let source = unique_name("rollup-src");
    let target = format!("{source}-h");
    let mappings = json!({"mappings": {"properties": {"t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "double"}}}});
    assert_eq!(
        put_index(&source, Some(&mappings)).await.status(),
        StatusCode::OK
    );
    let response = Client::new()
        .post(format!("{}/_bulk?refresh=true", base_url()))
        .header("content-type", "application/x-ndjson")
        .body(readings(&source))
        .send()
        .await
        .unwrap();
    let bulk: Value = response.json().await.unwrap();
    assert_eq!(bulk["errors"], false, "{bulk}");

    let id = unique_name("rollup-run");
    let (status, created) = call(
        Method::PUT,
        &jobs(&id),
        Some(&job(&source, &target, "Seconds")),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let mut explained = Value::Null;
    for _ in 0..240 {
        tokio::time::sleep(Duration::from_millis(500)).await;
        explained = call(Method::GET, &format!("{}/_explain", jobs(&id)), None)
            .await
            .1[&id]
            .clone();
        if explained["rollup_metadata"]["status"] == "finished" {
            break;
        }
    }
    let metadata = &explained["rollup_metadata"];
    assert_eq!(metadata["status"], "finished", "{explained}");
    assert_eq!(
        metadata["stats"]["documents_processed"],
        2 * 24 * 6 * 3 - 124
    );
    assert_eq!(metadata["stats"]["rollups_indexed"], 2 * 24 * 3);
    let finished = disabled(&id).await;
    // Created, given its metadata id by the first run, and disabled after it.
    assert_eq!(
        (&finished["_version"], &finished["rollup"]["enabled"]),
        (&json!(3), &json!(false)),
        "{finished}"
    );

    // OpenSearch makes the rolled-up documents visible at its next refresh.
    let (status, refreshed) = call(Method::POST, &format!("/{target}/_refresh"), None).await;
    assert_eq!(status, StatusCode::OK, "{refreshed}");
    // No `avg` or `value_count` under a `date_histogram`: on a one-segment rollup index OpenSearch 3.10.1 fails them
    // with a `null_pointer_exception` in their scripts (ADR 0013). Edgewit's unit tests cover them.
    let queries = [
        json!({"size": 0, "aggs": {"s": {"terms": {"field": "s"}, "aggs": {"h": {
            "date_histogram": {"field": "t", "fixed_interval": "2h"},
            "aggs": {"min": {"min": {"field": "v"}}, "max": {"max": {"field": "v"}}, "sum": {"sum": {"field": "v"}}}}}}}}),
        json!({"size": 0, "aggs": {"d": {"date_histogram": {"field": "t", "calendar_interval": "1d"},
            "aggs": {"max": {"max": {"field": "v"}}}}}}),
        json!({"size": 0,
            "query": {"bool": {"filter": [{"range": {"t": {"gte": T0 + 12 * HOUR, "lt": T0 + 30 * HOUR}}}, {"terms": {"s": ["s0", "s2"]}}]}},
            "aggs": {"s": {"terms": {"field": "s", "size": 1}}, "avg": {"avg": {"field": "v"}}}}),
        json!({"size": 0, "aggs": {"s": {"terms": {"field": "s"}, "aggs": {"avg": {"avg": {"field": "v"}}, "n": {"value_count": {"field": "v"}}}}}}),
    ];
    for query in &queries {
        let (status, plain) = call(Method::POST, &format!("/{source}/_search"), Some(query)).await;
        assert_eq!(status, StatusCode::OK, "{plain}");
        let (status, rolled) = call(Method::POST, &format!("/{target}/_search"), Some(query)).await;
        assert_eq!(status, StatusCode::OK, "{rolled}");
        assert_same(
            &plain["aggregations"],
            &rolled["aggregations"],
            "aggregations",
        );
    }

    let (status, refusal) = call(
        Method::POST,
        &format!("/{target}/_search"),
        Some(&json!({"aggs": {}})),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refusal}");
    assert_eq!(refusal["error"]["type"], "search_phase_execution_exception");
    assert_eq!(
        refusal["error"]["root_cause"][0]["reason"],
        "Rollup search must have size explicitly set to 0, but found -1"
    );

    call(Method::DELETE, &jobs(&id), None).await;
    delete_index_quietly(&target).await;
    delete_index_quietly(&source).await;
}
