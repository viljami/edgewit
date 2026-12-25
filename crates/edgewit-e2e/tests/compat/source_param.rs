//! `source` and `source_content_type`: the body of a request in its URL.
//! <https://docs.opensearch.org/3.10/api-reference/common-parameters/>

use std::fmt::Write as _;

use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
};

const JSON: &str = "&source_content_type=application/json";

/// The answers to `requests`: a method, a path, what the URL has as its body, more of the URL, and a body.
async fn answers(requests: &[(&str, &str, &str, &str, Option<&str>)]) -> Vec<Value> {
    let name = unique_name("source-param");
    put_index(
        &name,
        Some(&json!({"settings": {"number_of_shards": 1, "number_of_replicas": 0}})),
    )
    .await;
    let document = format!("/{name}/_doc/1?refresh=true");
    call("PUT", &document, Some(r#"{"a": "b c"}"#)).await;
    let mut out = Vec::new();
    for (method, path, source, more, body) in requests {
        let encoded = source.bytes().fold(String::new(), |mut out, byte| {
            write!(out, "%{byte:02X}").unwrap();
            out
        });
        let path = path.replace("{index}", &name);
        let url = format!("{path}?source={encoded}{more}");
        let (status, mut answer) = call(method, &url, *body).await;
        if let Some(parts) = answer.as_object_mut() {
            for changing in ["took", "_shards"] {
                parts.remove(changing);
            }
            if let Some(error) = parts.get_mut("error").and_then(Value::as_object_mut) {
                error.remove("caused_by");
            }
        }
        let shown = format!(
            "{method} {path} {source} {more} {}",
            body.unwrap_or_default()
        );
        let answer = json!([shown, status.as_u16(), answer]).to_string();
        out.push(serde_json::from_str(&answer.replace(&name, "{index}")).unwrap());
    }
    delete_index_quietly(&name).await;
    out
}

const ALL: &str = r#"{"query": {"match_all": {}}}"#;

const WORD: &str = r#"{"query": {"match": {"a": "b"}}}"#;

#[rstest]
#[case::get("searches_with_get", "GET")]
#[case::post("searches_with_post", "POST")]
#[tokio::test]
async fn searches_in_the_url(#[case] name: &str, #[case] method: &str) {
    let found = answers(&[
        (method, "/{index}/_search", ALL, JSON, None),
        (method, "/{index}/_count", ALL, JSON, None),
        (method, "/{index}/_validate/query", ALL, JSON, None),
        (method, "/{index}/_explain/1", WORD, JSON, None),
        (method, "/{index}/_mget", r#"{"ids": ["1"]}"#, JSON, None),
        (method, "/_analyze", r#"{"text": "a b"}"#, JSON, None),
        (
            method,
            "/_render/template",
            r#"{"source": {"size": 1}}"#,
            JSON,
            None,
        ),
        (
            method,
            "/{index}/_search/template",
            r#"{"source": {"size": 0}}"#,
            JSON,
            None,
        ),
    ])
    .await;
    assert_json_snapshot!(name, found);
}

#[tokio::test]
async fn what_the_url_may_hold() {
    let path = "/{index}/_search";
    let found = answers(&[
        (
            "GET",
            path,
            r#"{"size": 0}"#,
            "&source_content_type=application/json&q=a:b",
            None,
        ),
        (
            "GET",
            path,
            ALL,
            "&source_content_type=application/x-ndjson",
            None,
        ),
        ("GET", path, ALL, "", None),
        ("GET", path, ALL, "&source_content_type=text/plain", None),
        ("GET", path, ALL, "&source_content_type=x", None),
        ("GET", path, r#"{"query": {"nope": {}}}"#, JSON, None),
        ("GET", "/{index}", ALL, JSON, None),
        ("POST", "/{index}/_rollover", "{}", JSON, None),
    ])
    .await;
    assert_json_snapshot!(found);
}
