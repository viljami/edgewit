//! What a request for several documents asks for each of them, and what comes back.

use axum::{
    Router,
    extract::Request as Sent,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_test::TestServer;
use edgewit_core::term_vectors::Asked;
use rstest::rstest;
use serde_json::{Value, json};

use super::{ONLY_ASKED, Read, Request, layer};

/// Answers a request without a document in its path with `read`, and one for a document with what it was sent. The index
/// `closed` refuses it, `shut` does as a closed index, and `private` knows nobody.
fn server(read: Read) -> TestServer {
    let handler = async move |request: Sent| -> Response {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path().trim_end_matches('/').to_owned();
        if path.ends_with("termvectors") {
            let mut answer = StatusCode::OK.into_response();
            answer.extensions_mut().insert(read);
            return answer;
        }
        let refused = axum::Json(json!({"error": {"type": "closed"}, "status": 403}));
        if path.starts_with("/closed/") {
            return (StatusCode::FORBIDDEN, refused).into_response();
        }
        if path.starts_with("/shut/") {
            let shut = json!({"error": {"type": "index_closed_exception"}, "status": 400});
            return (StatusCode::BAD_REQUEST, axum::Json(shut)).into_response();
        }
        if path.starts_with("/private/") {
            return (StatusCode::UNAUTHORIZED, refused).into_response();
        }
        let bytes = axum::body::to_bytes(body, 1000).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let header = |name| {
            let value = parts.headers.get(name);
            value.map(|value| value.to_str().unwrap().to_owned())
        };
        axum::Json(json!({
            "sent": format!("{} {}", parts.method, parts.uri),
            "fields": body["fields"],
            "caller": header("x-caller"),
            "type": header(header::CONTENT_TYPE.as_str()),
            "length": header(header::CONTENT_LENGTH.as_str()),
        }))
        .into_response()
    };
    TestServer::new(layer(Router::new().fallback(handler)))
}

fn of(index: &str, id: Option<&str>) -> Request {
    Request {
        index: Some(index.to_owned()),
        id: id.map(str::to_owned),
        ..Request::default()
    }
}

async fn posted(read: Read, path: &str) -> axum_test::TestResponse {
    let request = server(read).post(path).add_header("x-caller", "kirk");
    request.text("{\"some\": \"body\"}").await
}

#[tokio::test]
async fn a_document_that_the_body_names_is_asked_for_by_its_path() {
    let request = Request {
        routing: Some("r&s".to_owned()),
        version: Some(3),
        version_type: Some("external".to_owned()),
        asked: Asked {
            fields: Some(vec!["a".to_owned()]),
            ..Asked::default()
        },
        ..of("lo gs", Some("a/b"))
    };
    let path = "/logs/_termvectors?preference=_local&realtime=false&fields=a&filter_path=*&pretty";
    let answer = posted(Read::One(Box::new(request)), path).await;

    let expected = json!({
        "sent": "GET /lo%20gs/_termvectors/a%2Fb?preference=_local&realtime=false&routing=r%26s&version=3\
                 &version_type=external&pretty=&filter_path=%2A",
        "fields": ["a"],
        "caller": "kirk",
        "type": "application/json",
        "length": null,
    });
    assert_eq!(answer.json::<Value>(), expected);
}

#[tokio::test]
async fn a_document_that_is_only_in_the_request_has_an_id_of_its_own() {
    let answer = posted(Read::One(Box::new(of("logs", None))), "/logs/_termvectors/").await;

    let sent = answer.json::<Value>()["sent"].clone();
    assert_eq!(sent, format!("GET /logs/_termvectors/{ONLY_ASKED}?"));
}

#[tokio::test]
async fn each_document_has_its_place() {
    let ids: Vec<String> = (0..20).map(|id| id.to_string()).collect();
    let mut requests: Vec<Request> = ids.iter().map(|id| of("logs", Some(id))).collect();
    requests[3] = of("closed", Some("3"));

    let answer = posted(
        Read::Several(requests),
        "/_mtermvectors?filter_path=docs.sent,docs.error,docs._id,docs._index&pretty",
    )
    .await;

    assert!(answer.text().starts_with("{\n  \"docs\""));
    let answer: Value = answer.json();
    let documents = answer["docs"].as_array().unwrap();
    assert_eq!(documents.len(), 20);
    for (id, document) in documents.iter().enumerate() {
        let expected = if id == 3 {
            json!({"_index": "closed", "_id": "3", "error": {"type": "closed"}})
        } else {
            json!({"sent": format!("GET /logs/_termvectors/{id}?")})
        };
        assert_eq!(document, &expected);
    }
}

#[tokio::test]
async fn a_closed_index_fails_them_all() {
    let requests = vec![of("logs", Some("1")), of("shut", Some("2"))];
    let answer = posted(Read::Several(requests), "/_mtermvectors").await;

    assert_eq!(answer.status_code(), StatusCode::BAD_REQUEST);
    let refused = json!({"error": {"type": "index_closed_exception"}, "status": 400});
    assert_eq!(answer.json::<Value>(), refused);
}

#[tokio::test]
async fn a_caller_whom_nobody_knows_is_told_so() {
    let requests = vec![of("private", Some("1")), of("logs", Some("2"))];
    let answer = posted(Read::Several(requests), "/_mtermvectors").await;

    assert_eq!(answer.status_code(), StatusCode::UNAUTHORIZED);
}

#[rstest]
#[case::document("/logs/_termvectors/1")]
#[case::other("/logs/_mget")]
#[tokio::test]
async fn other_requests_pass(#[case] path: &str) {
    let answer = posted(Read::Several(Vec::new()), path).await;

    let sent = answer.json::<Value>()["sent"].clone();
    assert_eq!(sent, format!("POST {path}"));
}
