//! The names of a request, `X-Opaque-Id` and `X-Request-Id`, and the settings that log requests and limit them.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/#x-opaque-id>

use edgewit_e2e::{base_url, client};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings::{lock, set},
};

/// The status and the body of `GET {path}` with the headers `sent`, and the two names that come back.
async fn named(path: &str, sent: &[(&str, &str)]) -> (u16, Value, [Option<String>; 2]) {
    let mut request = client().get(format!("{}{path}", base_url()));
    for (header, name) in sent {
        request = request.header(*header, *name);
    }
    let answer = request.send().await.expect("an answer");
    let status = answer.status().as_u16();
    let back = ["x-opaque-id", "x-request-id"].map(|header| {
        let name = answer.headers().get(header)?;
        Some(name.to_str().expect("text").to_owned())
    });
    (status, answer.json().await.expect("JSON"), back)
}

const OPAQUE: &str = "X-Opaque-Id";
const REQUEST: &str = "X-Request-Id";

#[rstest]
#[case::both(&[(OPAQUE, "a"), (REQUEST, "b")], [Some("a"), Some("b")])]
#[case::one(&[(REQUEST, "b")], [None, Some("b")])]
#[case::twice_the_same(&[(OPAQUE, "a"), (OPAQUE, "a")], [Some("a"), None])]
#[tokio::test]
async fn names_come_back_and_show_in_tasks(
    #[case] sent: &[(&str, &str)],
    #[case] expected: [Option<&str>; 2],
) {
    let path = "/_tasks?actions=cluster:monitor/tasks/lists&group_by=none";
    let (status, body, back) = named(path, sent).await;
    assert_eq!(status, 200);
    let headers: serde_json::Map<_, _> = [OPAQUE, REQUEST]
        .into_iter()
        .zip(expected)
        .filter_map(|(header, name)| Some((header.to_owned(), json!(name?))))
        .collect();
    let tasks = body["tasks"].as_array().expect("tasks");
    let headers = Value::from(headers);
    assert!(
        tasks.iter().any(|task| task["headers"] == headers),
        "{body}"
    );
    assert_eq!(back, expected.map(|name| name.map(str::to_owned)));
}

#[rstest]
#[case::two(&[(OPAQUE, "a"), (OPAQUE, "b")], json!("multiple values for single-valued header [X-Opaque-Id]."))]
#[case::two_of_a_proxy(&[(REQUEST, "a"), (REQUEST, "b")], json!("multiple values for single-valued header [X-Request-Id]."))]
#[case::empty(&[(REQUEST, "")], json!("X-Request-Id should not be null or empty"))]
#[tokio::test]
async fn a_name_cannot_be(#[case] sent: &[(&str, &str)], #[case] expected: Value) {
    let (status, body, back) = named("/", sent).await;
    let error = &body["error"];
    let reason = if error.is_string() {
        error
    } else {
        &error["reason"]
    };
    assert_eq!((status, reason), (400, &expected));
    assert!(back.contains(&Some(sent[0].1.to_owned())));
}

#[tokio::test]
async fn a_request_id_has_a_length() {
    let _alone = lock().await;
    let long = "a".repeat(129);
    let (status, body, _) = named("/", &[(REQUEST, &long)]).await;
    let reason = "X-Request-Id length [129] exceeds maximum allowed length [128]";
    assert_eq!((status, &body["error"]["reason"]), (400, &json!(reason)));
    assert_eq!(named("/", &[(REQUEST, &long[1..])]).await.0, 200);

    set("http.request_id.max_length", &json!(16)).await;
    let shorter = named("/", &[(REQUEST, &long[..17])]).await;
    set("http.request_id.max_length", &Value::Null).await;
    let reason = "X-Request-Id length [17] exceeds maximum allowed length [16]";
    assert_eq!(shorter.1["error"]["reason"], reason);
}

/// More than any other test sends at once.
const MOST: usize = 30;

#[tokio::test]
async fn a_request_has_only_so_many_templates() {
    let _alone = lock().await;
    let name = "search.max_multi_search_template_requests";
    set(name, &json!(MOST)).await;
    let templates = |count: usize| "{}\n{\"source\": \"{\\\"size\\\": 0}\"}\n".repeat(count);
    let path = "/_msearch/template";
    ok("POST", path, Some(&templates(MOST))).await;
    let more = refused("POST", path, Some(&templates(MOST + 1))).await;
    set(name, &Value::Null).await;
    let reason = "Batch size 31 exceeds search.max_multi_search_template_requests limit of 30. Reduce the number of templates \
                  per request or raise the limit.";
    let expected = "illegal_argument_exception".to_owned();
    assert_eq!(more, (400, expected, reason.to_owned()));
}

#[rstest]
#[case::level("logger._root", json!("x"), "illegal_argument_exception", "Unknown level constant [X].")]
#[case::at_start("logger.level", json!("info"), "settings_exception", "transient setting [logger.level], not dynamically updateable")]
#[case::disk_checks("monitor.fs.health.refresh_interval", json!("5s"), "settings_exception", "transient setting [monitor.fs.health.refresh_interval], not dynamically updateable")]
#[case::unnamed("logger.", json!("info"), "settings_exception", "transient setting [logger.], not recognized")]
#[case::short("http.request_id.max_length", json!(15), "illegal_argument_exception", "Failed to parse value [15] for setting [http.request_id.max_length] must be >= 16")]
#[case::long("http.request_id.max_length", json!(1025), "illegal_argument_exception", "Failed to parse value [1025] for setting [http.request_id.max_length] must be <= 1024")]
#[case::no_templates("search.max_multi_search_template_requests", json!(0), "illegal_argument_exception", "Failed to parse value [0] for setting [search.max_multi_search_template_requests] must be >= 1")]
#[case::no_shards("snapshot.max_shards_allowed_in_status_api", json!(0), "illegal_argument_exception", "Failed to parse value [0] for setting [snapshot.max_shards_allowed_in_status_api] must be >= 1")]
#[tokio::test]
async fn a_setting_cannot_be(
    #[case] name: &str,
    #[case] value: Value,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let body = json!({"transient": {name: value}}).to_string();
    let expected = (400, kind.to_owned(), reason.to_owned());
    let answer = refused("PUT", "/_cluster/settings", Some(&body)).await;
    assert_eq!(answer, expected);
}

#[tokio::test]
async fn the_log_of_requests_is_set_while_the_server_runs() {
    let _alone = lock().await;
    let settings = json!({"logger.org.opensearch.http.HttpTracer": "debug", "http.tracer.include": ["/a"], "http.tracer.exclude": ["/b"]});
    let body = json!({ "transient": settings }).to_string();
    let path = "/_cluster/settings?flat_settings=true";
    let set = ok("PUT", path, Some(&body)).await;
    let removed = json!({"transient": {"logger.*": null, "http.tracer.*": null}}).to_string();
    ok("PUT", path, Some(&removed)).await;
    assert_eq!(set["transient"], settings);
}
