//! Which requests are filled with the shapes of documents, and how the documents are read.

use std::sync::Arc;

use axum::{
    Json, Router,
    body::Bytes,
    extract::{Path, RawQuery},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::get,
};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use super::{has_query, layer};

/// Answers a `GET` of a document with one whose shape tells how it was asked for, and any other request with its body.
fn server() -> TestServer {
    let document = async |Path((index, id)): Path<(String, String)>,
                          RawQuery(query): RawQuery,
                          headers: HeaderMap|
           -> Response {
        let caller = headers.get("x-caller").and_then(|name| name.to_str().ok());
        let error = |status: StatusCode, kind: &str| {
            let error = json!({
                "type": kind, "reason": format!("{kind} of {index}"),
                "index": index, "index_uuid": "u", "resource.type": "index_expression",
            });
            (status, Json(json!({"error": error}))).into_response()
        };
        match (id.as_str(), caller) {
            (_, None) => (StatusCode::UNAUTHORIZED, "who?").into_response(),
            ("none", _) => (StatusCode::NOT_FOUND, Json(json!({"found": false}))).into_response(),
            ("no_index", _) => error(StatusCode::NOT_FOUND, "index_not_found_exception"),
            ("closed", _) => error(StatusCode::BAD_REQUEST, "index_closed_exception"),
            ("secret", _) => error(StatusCode::FORBIDDEN, "security_exception"),
            ("broken", _) => error(StatusCode::INTERNAL_SERVER_ERROR, "exception"),
            _ => {
                assert!(
                    !headers.contains_key("content-length")
                        && !headers.contains_key("content-type")
                );
                let from = format!("{index}/{id}?{}", query.unwrap_or_default());
                Json(json!({"_source": {"shape": from, "at": {"home": "there"}}})).into_response()
            }
        }
    };
    let router = Router::new()
        .route("/{index}/_doc/{id}", get(document))
        .fallback(async |body: Bytes| body);
    TestServer::new(layer(router, Arc::default()))
}

async fn sent(path: &str, body: &str) -> String {
    let request = server().post(path).add_header("x-caller", "kirk");
    let answer = request.text(body).await;
    answer.assert_status_ok();
    answer.text()
}

#[rstest]
#[case::only_an_id(json!({"id": "1"}), json!("shapes/1?"))]
#[case::all_of_it(json!({"index": "a b", "id": "x/y", "path": "shape", "routing": "r&s"}), json!("a b/x/y?routing=r%26s"))]
#[case::deeper(json!({"id": 5, "path": "at.home"}), json!("there"))]
#[tokio::test]
async fn a_search_is_given_the_shape(#[case] place: Value, #[case] shape: Value) {
    let body = json!({"query": {"geo_shape": {"s": {"indexed_shape": place}}}});
    let filled: Value = serde_json::from_str(&sent("/i/_search", &body.to_string()).await).unwrap();
    let place = &filled["query"]["geo_shape"]["s"]["indexed_shape"];
    assert_eq!(place["_edgewit_shape"], shape);
}

#[rstest]
#[case::no_document("none", &["illegal_argument_exception", "Shape with ID [none] not found"])]
#[case::no_index("no_index", &[
    "index_not_found_exception", "no such index [shapes]", "shapes", "_na_", "index_expression"
])]
#[case::closed("closed", &["index_closed_exception", "closed", "shapes", "u"])]
#[case::not_allowed("secret", &["security_exception", "security_exception of shapes"])]
#[case::failed("broken", &["illegal_argument_exception", "exception of shapes"])]
#[tokio::test]
async fn a_search_is_given_why_there_is_no_shape(#[case] id: &str, #[case] why: &[&str]) {
    let body = json!({"indexed_shape": {"id": id}}).to_string();
    let filled: Value = serde_json::from_str(&sent("/_search", &body).await).unwrap();
    assert_eq!(filled["indexed_shape"]["_edgewit_refused"], json!(why));
}

#[tokio::test]
async fn each_line_of_a_msearch_is_filled() {
    let line = |id: &str| json!({"indexed_shape": {"id": id}}).to_string();
    let filled = sent(
        "/_msearch",
        &format!("{{}}\n{}\n{{}}\n{}\n", line("1"), line("2")),
    )
    .await;
    let lines: Vec<&str> = filled.split('\n').collect();
    assert_eq!(lines.len(), 5);
    assert!(
        lines[1].contains("shapes/1?") && lines[3].contains("shapes/2?"),
        "{filled}"
    );
    assert_eq!((lines[0], lines[2], lines[4]), ("{}", "{}", ""));
}

#[tokio::test]
async fn a_caller_who_is_not_known_gets_the_answer_of_the_read() {
    for path in ["/_search", "/_msearch"] {
        let answer = server()
            .post(path)
            .text(r#"{"indexed_shape": {"id": "1"}}"#)
            .await;
        answer.assert_status(StatusCode::UNAUTHORIZED);
        answer.assert_text("who?");
    }
}

#[tokio::test]
async fn other_requests_pass_as_they_are() {
    let with = r#"{"indexed_shape": {"id": "1"}}"#;
    assert_eq!(sent("/i/_bulk", with).await, with);
    for body in [
        "",
        "{}",
        r#"{"q": "indexed_shape"}"#,
        r#"{"indexed_shape": "#,
    ] {
        assert_eq!(sent("/i/_search", body).await, body);
    }
}

#[rstest]
#[case("/_search", true)]
#[case("/a,b/_search", true)]
#[case("/a/_count", true)]
#[case("/_plugins/_asynchronous_search", true)]
#[case("/a/_plugins/_asynchronous_search", true)]
#[case("/_plugins/_asynchronous_search/stats", false)]
#[case("/_msearch", true)]
#[case("/a/_delete_by_query", true)]
#[case("/a/_update_by_query", true)]
#[case("/a/_validate/query", true)]
#[case("/a/_explain/1", true)]
#[case("/a/_doc/1", false)]
#[case("/a/_explain", false)]
#[case("/_search/scroll", false)]
#[case("/_bulk", false)]
fn some_requests_have_a_query(#[case] path: &str, #[case] expected: bool) {
    assert_eq!(has_query(path), expected);
}
