use axum::{Json, Router, body::to_bytes, extract::Request, http::StatusCode};
use rstest::rstest;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::{Method, Readable, layer, numbers, readable, settings};

fn completed(mut answer: Value, change: fn(&mut Value)) -> Value {
    change(&mut answer);
    answer
}

#[rstest]
#[case::bytes("size_in_bytes", json!(2776), "size", json!("2.7kb"))]
#[case::no_bytes("size_in_bytes", json!(0), "size", json!("0b"))]
#[case::unknown_bytes("max_bytes", json!(-1), "max", json!("-1"))]
#[case::millis("total_time_in_millis", json!(1500), "total_time", json!("1.5s"))]
#[case::short_millis("throttled_millis", json!(12), "throttled", json!("12ms"))]
#[case::no_millis("throttled_until_millis", json!(0), "throttled_until", json!("0s"))]
#[case::nanos("total_wait_time_in_nanos", json!(705_264), "total_wait_time", json!("705.2micros"))]
#[case::ns("avg_service_time_ns", json!(538_600), "avg_service_time", json!("538.6micros"))]
#[case::date("start_time_in_millis", json!(1_798_391_051_189_i64), "start_time", json!("2026-12-27T17:04:11.189Z"))]
#[case::no_throttling("source_throttle_time_in_millis", json!(0), "source_throttle_time", json!("-1"))]
#[case::throttling("target_throttle_time_in_millis", json!(5), "target_throttle_time", json!("5ms"))]
#[case::share("active_shards_percent_as_number", json!(60.891_781), "active_shards_percent", json!("60.8%"))]
#[case::whole_share("active_shards_percent_as_number", json!(100.0), "active_shards_percent", json!("100%"))]
#[case::set("fixed_bit_set_memory_in_bytes", json!(1), "fixed_bit_set", json!("1b"))]
#[case::sent("total_bytes_sent", json!(1024), "total_sent_size", json!("1kb"))]
#[case::received("total_bytes_received", json!(7), "total_received_size", json!("7b"))]
fn a_number_gets_a_readable_form(
    #[case] raw: &str,
    #[case] number: Value,
    #[case] name: &str,
    #[case] text: Value,
) {
    let answer = json!({"parts": [{ raw: number }]});

    let expected = json!({"parts": [{ raw: number, name: text }]});
    assert_eq!(completed(answer, numbers), expected);
}

#[rstest]
#[case::a_count(json!({"docs": 5, "size_in_bytes": "5"}))]
#[case::only_an_ending(json!({"_bytes": 5}))]
#[case::disks(json!({"io_stats": {"total": {"io_time_in_millis": 5}}}))]
#[case::native_memory(json!({"native_memory": {"total_estimated_bytes": 5}}))]
#[case::resources(json!({"resource_stats": {"total": {"memory_in_bytes": 5}}}))]
fn what_opensearch_leaves_alone(#[case] answer: Value) {
    assert_eq!(completed(answer.clone(), numbers), answer);
}

#[test]
fn the_settings_of_an_index_say_its_date_and_versions() {
    let answer = json!({"a": {"mappings": {"size_in_bytes": 5}, "settings": {"index": {
        "creation_date": "1798391051189", "version": {"created": "137317927", "upgraded": "136407827"},
    }}}, "b": {"mappings": {}}});

    let expected = json!({"a": {"mappings": {"size_in_bytes": 5}, "settings": {"index": {
        "creation_date": "1798391051189", "creation_date_string": "2026-12-27T17:04:11.189Z",
        "version": {
            "created": "137317927", "created_string": "3.10.1", "upgraded": "136407827", "upgraded_string": "2.19.0",
        },
    }}}, "b": {"mappings": {}}});
    assert_eq!(completed(answer, settings), expected);
}

#[test]
fn flat_settings_say_them_too() {
    let answer = json!({"a": {"settings": {
        "index.creation_date": "0", "index.version.created": "137317927", "index.version.upgraded": "137317927",
    }}});

    let shown = completed(answer, settings);
    let settings = &shown["a"]["settings"];
    assert_eq!(
        settings["index.creation_date_string"],
        "1970-01-01T00:00:00.000Z"
    );
    assert_eq!(settings["index.version.created_string"], "3.10.1");
    assert_eq!(settings["index.version.upgraded_string"], "3.10.1");
}

const NUMBERS: Option<Readable> = Some(Readable::Numbers);
const SETTINGS: Option<Readable> = Some(Readable::Settings);

#[rstest]
#[case::health("GET", "/_cluster/health/a", NUMBERS)]
#[case::cluster_stats("GET", "/_cluster/stats", NUMBERS)]
#[case::state("GET", "/_cluster/state", None)]
#[case::nodes("GET", "/_nodes/n1/stats/jvm", NUMBERS)]
#[case::tasks("GET", "/_tasks", NUMBERS)]
#[case::reindex("POST", "/_reindex", NUMBERS)]
#[case::stats("GET", "/_stats/docs", NUMBERS)]
#[case::stats_of_an_index("GET", "/a/_stats", NUMBERS)]
#[case::recovery_of_all("GET", "/_all/_recovery", NUMBERS)]
#[case::by_query("POST", "/a/_delete_by_query", NUMBERS)]
#[case::data_streams("GET", "/_data_stream/_stats", NUMBERS)]
#[case::a_data_stream("GET", "/_data_stream/a/_stats", NUMBERS)]
#[case::its_definition("GET", "/_data_stream/a", None)]
#[case::an_index("GET", "/a", SETTINGS)]
#[case::every_index("GET", "/_all", SETTINGS)]
#[case::creation("PUT", "/a", None)]
#[case::settings("GET", "/a/_settings/index.uuid", SETTINGS)]
#[case::all_settings("GET", "/_settings", SETTINGS)]
#[case::a_change("PUT", "/a/_settings", None)]
#[case::a_document("GET", "/a/_doc/1", None)]
#[case::a_search("POST", "/_search", None)]
#[case::a_route("GET", "/_search", None)]
#[case::the_root("GET", "/", None)]
fn the_path_says_what_is_readable(
    #[case] method: Method,
    #[case] path: &str,
    #[case] expected: Option<Readable>,
) {
    assert_eq!(readable(&method, path), expected);
}

/// The answer to `path` of a server that says a size and the query it gets.
async fn answer(path: &str) -> (u16, String) {
    let shown = |request: Request| async move {
        let wrong = request.uri().path() == "/_nodes/wrong";
        let status = [StatusCode::OK, StatusCode::BAD_REQUEST][usize::from(wrong)];
        let query = request.uri().query().unwrap_or("none").to_owned();
        (status, Json(json!({"query": query, "size_in_bytes": 1024})))
    };
    let router = layer(Router::new().fallback(shown));
    let request = Request::builder().uri(path).body(axum::body::Body::empty());
    let response = router.oneshot(request.unwrap()).await.unwrap();
    let status = response.status().as_u16();
    let bytes = to_bytes(response.into_body(), 1000).await.unwrap();
    (status, String::from_utf8(bytes.to_vec()).unwrap())
}

#[rstest]
#[case::asked(
    "/_nodes?human&a=1",
    200,
    r#"{"query":"a=1","size":"1kb","size_in_bytes":1024}"#
)]
#[case::asked_not_to("/_nodes?human=false", 200, r#"{"query":"none","size_in_bytes":1024}"#)]
#[case::not_asked("/_nodes?a=1", 200, r#"{"query":"a=1","size_in_bytes":1024}"#)]
#[case::an_error("/_nodes/wrong?human", 400, r#"{"query":"none","size_in_bytes":1024}"#)]
#[case::nothing_to_read("/_search?human", 200, r#"{"query":"none","size_in_bytes":1024}"#)]
#[case::pretty(
    "/_nodes?human&pretty",
    200,
    "{\n  \"query\": \"pretty\",\n  \"size\": \"1kb\",\n  \"size_in_bytes\": 1024\n}\n"
)]
#[tokio::test]
async fn an_answer_is_made_readable(#[case] path: &str, #[case] status: u16, #[case] text: &str) {
    assert_eq!(answer(path).await, (status, text.to_owned()));
}

#[tokio::test]
async fn human_is_a_flag() {
    let (status, text) = answer("/_nodes?human=x").await;

    assert_eq!(status, 400);
    assert!(text.contains("Failed to parse value [x] as only [true] or [false] are allowed."));
}
