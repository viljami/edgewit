use axum::{Json, http::StatusCode, routing::get};
use rstest::rstest;
use serde_json::json;
use tower::ServiceExt;

use super::*;

/// The status, the type and the text of the answer to `path`, which tells the query that its route sees.
async fn answer(path: &str, accept: &str) -> (StatusCode, String, String) {
    let shown = |uri: Uri| async move { Json(json!({ "query": uri.query() })) };
    let router = Router::new()
        .route("/text", get(|| async { "a: b" }))
        .route("/empty", get(|| async { ([(CONTENT_TYPE, JSON)], "") }))
        .route("/broken", get(|| async { ([(CONTENT_TYPE, JSON)], "{") }))
        .fallback(shown);
    let request = Request::builder()
        .uri(path)
        .header(ACCEPT, accept)
        .body(Body::empty())
        .unwrap();
    let response = layer(router).oneshot(request).await.unwrap();
    let status = response.status();
    let header = |name| {
        let value: Option<&HeaderValue> = response.headers().get(name);
        value.map(|value| value.to_str().unwrap().to_owned())
    };
    let (kind, length) = (header(CONTENT_TYPE), header(CONTENT_LENGTH));
    let bytes = to_bytes(response.into_body(), 1000).await.unwrap();
    if kind.as_deref() == Some(YAML) {
        assert_eq!(length, Some(bytes.len().to_string()));
    }
    let text = String::from_utf8(bytes.to_vec()).unwrap();
    (status, kind.unwrap_or_default(), text)
}

const JSON: &str = "application/json";

#[rstest]
#[case::parameter("/a?format=yaml&b=1", "*/*", "---\nquery: \"b=1\"\n")]
#[case::in_capitals("/a?format=YAML", "*/*", "---\nquery: null\n")]
#[case::header("/a?b=1", "application/yaml", "---\nquery: \"b=1\"\n")]
#[case::a_table("/_cat/health?format=yaml&v", "*/*", "---\nquery: \"v&format=json\"\n")]
#[case::a_table_by_its_header(
    "/_list/indices",
    "application/yaml",
    "---\nquery: \"format=json\"\n"
)]
#[tokio::test]
async fn yaml_is_answered_where_it_is_asked_for(
    #[case] path: &str,
    #[case] accept: &str,
    #[case] text: &str,
) {
    let expected = (StatusCode::OK, YAML.to_owned(), text.to_owned());
    assert_eq!(answer(path, accept).await, expected);
}

#[rstest]
#[case::not_given("/a?b=1", "*/*", r#"{"query":"b=1"}"#)]
#[case::json("/a?format=json", YAML, r#"{"query":null}"#)]
#[case::unknown("/a?format=x&b=1", "*/*", r#"{"query":"b=1"}"#)]
#[case::one_of_several("/a", "application/yaml, */*", r#"{"query":null}"#)]
#[case::a_table("/_cat/health?format=text", "*/*", r#"{"query":"format=text"}"#)]
#[case::a_plugin("/_plugins/_sql?format=yaml", YAML, r#"{"query":"format=yaml"}"#)]
#[case::an_old_plugin("/_opendistro/_sql?format=raw", "*/*", r#"{"query":"format=raw"}"#)]
#[tokio::test]
async fn json_stays(#[case] path: &str, #[case] accept: &str, #[case] text: &str) {
    let expected = (StatusCode::OK, JSON.to_owned(), text.to_owned());
    assert_eq!(answer(path, accept).await, expected);
}

#[rstest]
#[case::empty("/empty?format=yaml", YAML, "")]
#[case::broken("/broken?format=yaml", JSON, "{")]
#[tokio::test]
async fn what_is_no_document_stays(#[case] path: &str, #[case] kind: &str, #[case] text: &str) {
    let expected = (StatusCode::OK, kind.to_owned(), text.to_owned());
    assert_eq!(answer(path, "*/*").await, expected);
}

#[tokio::test]
async fn a_text_stays() {
    let (_, kind, text) = answer("/text?format=yaml", "*/*").await;

    assert_eq!(
        (kind.as_str(), text.as_str()),
        ("text/plain; charset=utf-8", "a: b")
    );
}

#[tokio::test]
async fn formats_of_bytes_are_refused() {
    let (status, _, text) = answer("/_cat/health?format=cbor", "*/*").await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert!(
        text.contains("Edgewit supports format [json] and [yaml], got [cbor]"),
        "{text}"
    );
}
