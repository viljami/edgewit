//! Ingest processors that parse text (`grok`, `dissect`, `kv`, `csv`, `html_strip`) or derive values (`fingerprint`,
//! `community_id`, `date_index_name`), and the grok patterns API, as OpenSearch 3.10.1 answers them.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/index-processors/>

use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
    ingest_processors::simulate,
};

async fn check(cases: Vec<(Value, Value, Result<Value, &str>)>) {
    for (processor, source, expected) in cases {
        let expected = expected.map_err(str::to_owned);
        assert_eq!(
            simulate(&processor, &source).await,
            expected,
            "{processor} on {source}"
        );
    }
}

#[tokio::test]
async fn grok_and_dissect_parse_as_opensearch_does() {
    check(vec![
        (
            json!({"grok": {"field": "m", "patterns": ["%{IP:client} %{WORD:method} %{URIPATHPARAM:path} %{NUMBER:bytes:int}"]}}),
            json!({"m": "55.3.244.1 GET /index.html?a=1 15824"}),
            Ok(json!({"m": "55.3.244.1 GET /index.html?a=1 15824", "client": "55.3.244.1",
                      "method": "GET", "path": "/index.html?a=1", "bytes": 15824})),
        ),
        (
            json!({"grok": {"field": "m", "patterns": ["%{FAVORITE_DOG:dog} %{NUMBER:n:float}", "%{WORD:other}"],
                            "pattern_definitions": {"FAVORITE_DOG": "beagle|collie"}, "trace_match": true}}),
            json!({"m": "x"}),
            Ok(json!({"m": "x", "other": "x"})),
        ),
        (
            json!({"grok": {"field": "m", "patterns": ["%{HTTPDATE:at} %{LOGLEVEL:level}"]}}),
            json!({"m": "10/Oct/2000:13:55:36 -0700 WARN"}),
            Ok(json!({"m": "10/Oct/2000:13:55:36 -0700 WARN", "at": "10/Oct/2000:13:55:36 -0700", "level": "WARN"})),
        ),
        (
            json!({"grok": {"field": "m", "patterns": ["%{NUMBER:n}"]}}),
            json!({"m": "abc"}),
            Err("Provided Grok expressions do not match field value: [abc]"),
        ),
        (
            json!({"dissect": {"field": "m", "pattern": "%{a} %{+a} %{*k} %{&k}"}}),
            json!({"m": "x y key val"}),
            Ok(json!({"m": "x y key val", "a": "xy", "key": "val"})),
        ),
        (
            json!({"dissect": {"field": "m", "pattern": "%{a->} %{b} %{+b}", "append_separator": "+"}}),
            json!({"m": "left    x y"}),
            Ok(json!({"m": "left    x y", "a": "left", "b": "x+y"})),
        ),
        (
            json!({"dissect": {"field": "m", "pattern": "%{a} %{b}"}}),
            json!({"m": "nospace"}),
            Err("Unable to find match for dissect pattern: %{a} %{b} against source: nospace"),
        ),
    ])
    .await;
}

#[tokio::test]
async fn kv_csv_and_html_strip_parse_as_opensearch_does() {
    check(vec![
        (
            json!({"kv": {"field": "m", "field_split": "&", "value_split": "=", "target_field": "q",
                          "exclude_keys": ["b"], "prefix": "p_"}}),
            json!({"m": "a=1&b=2&c=3&a=4"}),
            Ok(json!({"m": "a=1&b=2&c=3&a=4", "q": {"p_a": ["1", "4"], "p_c": "3"}})),
        ),
        (
            json!({"kv": {"field": "m", "field_split": " ", "value_split": "=", "trim_value": "\"", "strip_brackets": true}}),
            json!({"m": "a=\"x\" b=(y) c=<z>"}),
            Ok(json!({"m": "a=\"x\" b=(y) c=<z>", "a": "x", "b": "y", "c": "z"})),
        ),
        (
            json!({"kv": {"field": "m", "field_split": " ", "value_split": "="}}),
            json!({"m": "nokey"}),
            Err("field [m] does not contain value_split [=]"),
        ),
        (
            json!({"csv": {"field": "m", "target_fields": ["a", "b", "c"], "trim": true, "empty_value": "-"}}),
            json!({"m": "x, \"y,\"\"z\"\"\" ,"}),
            Ok(json!({"m": "x, \"y,\"\"z\"\"\" ,", "a": "x", "b": "y,\"z\""})),
        ),
        (
            json!({"html_strip": {"field": "m"}}),
            json!({"m": "<p>a <b>bold</b> &amp; <script>x()</script>c&nbsp;d</p>"}),
            Ok(json!({"m": "\na bold & \nc d\n"})),
        ),
    ])
    .await;
}

#[tokio::test]
async fn fingerprint_and_community_id_hash_as_opensearch_does() {
    check(vec![
        (
            json!({"fingerprint": {"fields": ["b", "a"]}}),
            json!({"a": 1, "b": {"c": "x"}}),
            Ok(json!({"a": 1, "b": {"c": "x"}, "fingerprint": "SHA-1@2.16.0:fCsNDOSG/K4Rs5Z9cdp7IAOse6A="})),
        ),
        (
            json!({"fingerprint": {"fields": ["a"], "hash_method": "SHA-256@2.16.0", "target_field": "f"}}),
            json!({"a": "x"}),
            Ok(json!({"a": "x", "f": "SHA-256@2.16.0:+Evi39sey8YcMKdQ8b80bge/B/neFvLerpGgRzuxtoE="})),
        ),
        (
            json!({"community_id": {"source_ip_field": "s", "source_port_field": "sp", "destination_ip_field": "d",
                                    "destination_port_field": "dp", "iana_protocol_number_field": "p"}}),
            json!({"s": "66.35.250.204", "sp": 80, "d": "128.232.110.120", "dp": 34855, "p": 6}),
            Ok(json!({"s": "66.35.250.204", "sp": 80, "d": "128.232.110.120", "dp": 34855, "p": 6,
                      "community_id": "1:LQU9qZlK+B5F3KDmev6m5PMibrg="})),
        ),
    ])
    .await;
}

#[tokio::test]
async fn date_index_name_routes_a_write_to_the_rounded_index() {
    let prefix = unique_name("dated");
    let index = format!("{prefix}-2026-12-01");
    assert_eq!(
        put_index(&index, None).await.status(),
        reqwest::StatusCode::OK
    );
    let pipeline = unique_name("monthly");
    let body = json!({"processors": [{"date_index_name": {"field": "at", "index_name_prefix": format!("{prefix}-"), "date_rounding": "M"}}]});
    ok(
        "PUT",
        &format!("/_ingest/pipeline/{pipeline}"),
        Some(&body.to_string()),
    )
    .await;
    let body = json!({
        "pipeline": {"processors": [{"date_index_name": {"field": "at", "index_name_prefix": "logs-",
            "date_rounding": "d", "index_name_format": "yyyyMMdd", "timezone": "+02:00"}}]},
        "docs": [{"_source": {"at": "2026-12-19T23:30:00.000Z"}}],
    });
    let simulated = ok(
        "POST",
        "/_ingest/pipeline/_simulate",
        Some(&body.to_string()),
    )
    .await;

    let (status, written) = call(
        "PUT",
        &format!("/{prefix}/_doc/1?pipeline={pipeline}&refresh=true"),
        Some(r#"{"at":"2026-12-19T10:30:00.000Z"}"#),
    )
    .await;
    let stored = ok("GET", &format!("/{index}/_doc/1"), None).await;
    ok("DELETE", &format!("/_ingest/pipeline/{pipeline}"), None).await;
    delete_index_quietly(&index).await;
    assert_eq!(status, reqwest::StatusCode::CREATED, "{written}");
    assert_eq!(written["_index"], index.as_str());
    assert_eq!(stored["_source"], json!({"at": "2026-12-19T10:30:00.000Z"}));
    assert_eq!(
        simulated["docs"][0]["doc"]["_index"],
        "<logs-{20261219||/d{yyyyMMdd|+02:00}}>"
    );
}

#[tokio::test]
async fn the_grok_patterns_api_lists_the_built_in_patterns() {
    let answer = ok("GET", "/_ingest/processor/grok?s", None).await;
    let patterns = answer["patterns"].as_object().expect("patterns");
    assert_eq!(patterns.len(), 312);
    assert_eq!(patterns["USERNAME"], "[a-zA-Z0-9._-]+");
    assert_eq!(patterns["IPORHOST"], "(?:%{IP}|%{HOSTNAME})");
}

#[tokio::test]
async fn bad_parser_options_are_refused_as_opensearch_refuses_them() {
    let cases = [
        (
            json!({"grok": {"field": "m", "patterns": ["%{NOPE:n}"]}}),
            "[patterns] Invalid regex pattern found in: [%{NOPE:n}]. Unable to find pattern [NOPE] in Grok's pattern dictionary",
        ),
        (
            json!({"grok": {"field": "m", "patterns": ["%{A}"], "pattern_definitions": {"A": "%{B}", "B": "%{A}"}}}),
            "[patterns] Invalid regex pattern found in: [%{A}]. circular reference in pattern [B][%{A}] back to pattern [A]",
        ),
        (
            json!({"csv": {"field": "m", "target_fields": ["a"], "separator": ";;"}}),
            "[separator] separator has to be single character like , or ;",
        ),
        (
            json!({"community_id": {"source_ip_field": "s", "destination_ip_field": "d", "seed": 70000}}),
            "[seed] seed must be between 0 and 65535",
        ),
    ];
    for (processor, reason) in cases {
        let body =
            json!({"pipeline": {"processors": [processor]}, "docs": [{"_source": {}}]}).to_string();
        let answer = refused("POST", "/_ingest/pipeline/_simulate", Some(&body)).await;
        assert_eq!(
            answer,
            (400, "parse_exception".to_owned(), reason.to_owned()),
            "{processor}"
        );
    }
}
