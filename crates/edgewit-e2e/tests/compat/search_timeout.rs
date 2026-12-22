//! `timeout` and `search.default_search_timeout`, as OpenSearch 3.10.1 takes them: a search past its time answers what
//! it found with `timed_out: true`.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use std::fmt::Write as _;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

/// How many documents the costly search aggregates.
const DOCS: usize = 200_000;

/// An index of [`DOCS`] documents with `n` = their number.
async fn numbers() -> String {
    let name = unique_name("search-timeout");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {"n": {"type": "long"}}},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    for start in (0..DOCS).step_by(20_000) {
        let mut lines = String::new();
        for n in start..start + 20_000 {
            writeln!(lines, "{{\"index\":{{}}}}\n{{\"n\":{n}}}").unwrap();
        }
        let answer = ok("POST", &format!("/{name}/_bulk"), Some(&lines)).await;
        assert_eq!(answer["errors"], false);
    }
    ok("POST", &format!("/{name}/_refresh"), None).await;
    name
}

/// An index of one document.
async fn one_document() -> String {
    let name = unique_name("search-timeout");
    put_index(&name, None).await;
    let path = format!("/{name}/_doc/1?refresh=true");
    let (status, answer) = call("PUT", &path, Some("{\"n\":1}")).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    name
}

/// A search that takes OpenSearch far longer than the 200 ms its clock moves by, with `extra` keys.
fn costly(extra: &Value) -> Value {
    let aggs: Map<String, Value> = (0..40)
        .map(|n| {
            (
                format!("p{n}"),
                json!({"percentiles": {"field": "n", "percents": [50]}}),
            )
        })
        .collect();
    let mut body = json!({"size": 0, "query": {"range": {"n": {"gte": 0}}}, "aggs": aggs});
    for (key, value) in extra.as_object().unwrap() {
        body[key] = value.clone();
    }
    body
}

/// The shape of a search answer: every value replaced by its type, but `timed_out` and `_shards` as they are.
/// `terminated_early` is left out: OpenSearch sets it by how it counted the hits.
fn shape(answer: &Value) -> Value {
    fn types(value: &Value) -> Value {
        match value {
            Value::Object(fields) => fields
                .iter()
                .map(|(key, value)| (key.clone(), types(value)))
                .collect(),
            Value::Array(items) => items.iter().map(types).collect(),
            Value::Number(_) => json!("number"),
            Value::String(_) => json!("string"),
            other => other.clone(),
        }
    }
    let mut shape = types(answer);
    shape["_shards"] = answer["_shards"].clone();
    let fields = shape.as_object_mut().unwrap();
    fields.remove("terminated_early");
    let aggs = fields.remove("aggregations").unwrap();
    assert_eq!(aggs.as_object().unwrap().len(), 40, "{answer}");
    shape["p0"] = aggs["p0"].clone();
    shape
}

fn timed_out_shape() -> Value {
    json!({
        "took": "number",
        "timed_out": true,
        "_shards": {"total": 1, "successful": 1, "skipped": 0, "failed": 0},
        "hits": {
            "total": {"value": "number", "relation": "string"},
            "max_score": null,
            "hits": [],
        },
        "p0": {"values": {"50.0": "number"}},
    })
}

#[tokio::test]
async fn a_search_past_its_timeout_answers_what_it_found() {
    let name = numbers().await;
    let path = format!("/{name}/_search");
    let late = costly(&json!({"timeout": "1ms"})).to_string();

    let in_body = ok("POST", &path, Some(&late)).await;
    let in_url = ok(
        "POST",
        &format!("{path}?timeout=1ms"),
        Some(&costly(&json!({"timeout": "1m"})).to_string()),
    )
    .await;
    let in_time = ok(
        "POST",
        &path,
        Some(&costly(&json!({"timeout": "1m"})).to_string()),
    )
    .await;
    let msearch = ok(
        "POST",
        &format!("/{name}/_msearch"),
        Some(&format!("{{}}\n{late}\n")),
    )
    .await;
    let pit = ok(
        "POST",
        &format!("/{name}/_search/point_in_time?keep_alive=1m"),
        None,
    )
    .await;
    let in_pit = costly(&json!({"timeout": "1ms", "pit": {"id": pit["pit_id"]}})).to_string();
    let in_pit = ok("POST", "/_search", Some(&in_pit)).await;
    let scrolled =
        costly(&json!({"timeout": "1ms", "size": 1, "track_total_hits": true})).to_string();
    let scrolled = ok("POST", &format!("{path}?scroll=1m"), Some(&scrolled)).await;

    delete_index_quietly(&name).await;
    assert_eq!(shape(&in_body), timed_out_shape());
    assert_eq!(shape(&in_url), timed_out_shape(), "the URL's timeout wins");
    assert_eq!(in_time["timed_out"], false);
    let mut item = msearch["responses"][0].clone();
    assert_eq!(
        item.as_object_mut().unwrap().remove("status"),
        Some(json!(200))
    );
    assert_eq!(shape(&item), timed_out_shape());
    assert_eq!(in_pit["timed_out"], true);
    // OpenSearch does not time a scroll: a page must not leave out hits.
    assert_eq!(scrolled["timed_out"], false);
    assert_eq!(scrolled["hits"]["total"]["value"], DOCS);
}

#[rstest]
#[case::no_unit(json!("1"), "failed to parse setting [timeout] with value [1] as a time value: unit is missing or unrecognized")]
#[case::number(json!(1), "failed to parse setting [timeout] with value [1] as a time value: unit is missing or unrecognized")]
#[case::not_a_time(json!("abc"), "failed to parse setting [timeout] with value [abc] as a time value: unit is missing or unrecognized")]
#[case::boolean(json!(true), "failed to parse setting [timeout] with value [true] as a time value: unit is missing or unrecognized")]
#[case::empty(json!(""), "failed to parse setting [timeout] with value [] as a time value: unit is missing or unrecognized")]
#[case::negative(json!("-5s"), "failed to parse setting [timeout] with value [-5s] as a time value: negative durations are not supported")]
#[case::fraction(json!("1.5s"), "failed to parse [1.5s], fractional time values are not supported")]
#[tokio::test]
async fn a_malformed_timeout_is_refused(#[case] timeout: Value, #[case] reason: &str) {
    let name = unique_name("bad-timeout");
    put_index(&name, None).await;
    let body = json!({"timeout": timeout}).to_string();
    let in_url = timeout
        .as_str()
        .map_or_else(|| timeout.to_string(), str::to_owned);

    let search = refused("POST", &format!("/{name}/_search"), Some(&body)).await;
    let url = refused("GET", &format!("/{name}/_search?timeout={in_url}"), None).await;
    let msearch = format!("{{}}\n{body}\n");
    let msearch = refused("POST", &format!("/{name}/_msearch"), Some(&msearch)).await;

    delete_index_quietly(&name).await;
    let expected = (
        400,
        "illegal_argument_exception".to_owned(),
        reason.to_owned(),
    );
    assert_eq!(search, expected);
    assert_eq!(url, expected);
    assert_eq!(msearch, expected);
}

#[rstest]
#[case::null(json!(null), "Unknown key for a VALUE_NULL in [timeout].")]
#[case::object(json!({}), "Unknown key for a START_OBJECT in [timeout].")]
#[case::array(json!([]), "Unknown key for a START_ARRAY in [timeout].")]
#[tokio::test]
async fn a_timeout_that_is_no_value_is_refused(#[case] timeout: Value, #[case] reason: &str) {
    let name = unique_name("bad-timeout");
    put_index(&name, None).await;

    let body = json!({"timeout": timeout}).to_string();
    let search = refused("POST", &format!("/{name}/_search"), Some(&body)).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        search,
        (400, "parsing_exception".to_owned(), reason.to_owned())
    );
}

#[tokio::test]
async fn minus_one_and_a_long_timeout_change_nothing() {
    let name = one_document().await;

    for timeout in ["-1", "-1ms", "0", "5 S", "1d"] {
        let body = json!({"timeout": timeout}).to_string();
        let answer = ok("POST", &format!("/{name}/_search"), Some(&body)).await;
        assert_eq!(answer["timed_out"], false, "{timeout}");
        assert_eq!(answer["hits"]["total"]["value"], 1, "{timeout}");
    }
    delete_index_quietly(&name).await;
}

#[tokio::test]
async fn counts_msearch_headers_and_scroll_pages_take_no_timeout() {
    let name = one_document().await;
    let page = ok("POST", &format!("/{name}/_search?scroll=1m"), Some("{}")).await;
    let page = json!({"scroll": "1m", "scroll_id": page["_scroll_id"]}).to_string();

    let count = refused("GET", &format!("/{name}/_count?timeout=1s"), None).await;
    let count_body = json!({"timeout": "1s"}).to_string();
    let count_body = refused("POST", &format!("/{name}/_count"), Some(&count_body)).await;
    let header = "{\"timeout\":\"1s\"}\n{}\n";
    let header = refused("POST", &format!("/{name}/_msearch"), Some(header)).await;
    let msearch = format!("/{name}/_msearch?timeout=1s");
    let msearch = refused("POST", &msearch, Some("{}\n{}\n")).await;
    let scroll = refused("POST", "/_search/scroll?timeout=1s", Some(&page)).await;

    delete_index_quietly(&name).await;
    let refusal = |reason: String| (400, "illegal_argument_exception".to_owned(), reason);
    let unrecognized = |path: &str| {
        refusal(format!(
            "request [{path}] contains unrecognized parameter: [timeout]"
        ))
    };
    assert_eq!(count, unrecognized(&format!("/{name}/_count")));
    assert_eq!(
        count_body,
        (
            400,
            "parsing_exception".to_owned(),
            "request does not support [timeout]".to_owned()
        )
    );
    assert_eq!(
        header,
        refusal("key [timeout] is not supported in the metadata section".to_owned())
    );
    assert_eq!(msearch, unrecognized(&format!("/{name}/_msearch")));
    assert_eq!(scroll, unrecognized("/_search/scroll"));
}

/// Long enough to change no other test's searches, which run at the same time.
#[tokio::test]
async fn the_default_timeout_is_set_read_and_reset() {
    let path = "/_cluster/settings?flat_settings=true";
    let set =
        |value: Value| json!({"transient": {"search.default_search_timeout": value}}).to_string();

    let answer = ok("PUT", path, Some(&set(json!("61m")))).await;
    assert_eq!(
        answer["transient"],
        json!({"search.default_search_timeout": "61m"})
    );
    let read = ok("GET", path, None).await;
    assert_eq!(read["transient"]["search.default_search_timeout"], "61m");
    ok("PUT", path, Some(&set(Value::Null))).await;
    let reset = ok("GET", &format!("{path}&include_defaults=true"), None).await;
    assert!(reset["transient"]["search.default_search_timeout"].is_null());
    assert_eq!(reset["defaults"]["search.default_search_timeout"], "-1");

    for (value, reason) in [
        ("1", "as a time value: unit is missing or unrecognized"),
        (
            "-5s",
            "as a time value: negative durations are not supported",
        ),
    ] {
        let (status, body) = call("PUT", path, Some(&set(json!(value)))).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(
            body["error"]["reason"],
            format!(
                "failed to parse setting [search.default_search_timeout] with value [{value}] {reason}"
            )
        );
    }
}
