//! What of a request for a template goes on to the search, and what comes back.

use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use axum_test::TestServer;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Rendered, check_count, layer, searched_path};

/// Answers a template with a search, `refused` having failed, and a search with what it was sent. An index `closed`
/// refuses searches.
fn server(refused: Vec<(usize, Value)>) -> TestServer {
    let handler = async move |request: Request| -> Response {
        let (parts, body) = request.into_parts();
        let path = parts.uri.path().to_owned();
        if path.starts_with("/closed/") && !path.ends_with("/template") {
            return (StatusCode::FORBIDDEN, "closed").into_response();
        }
        if path.ends_with("/template") {
            let mut answer = "made".into_response();
            let body = "{\"size\":1}".into();
            answer.extensions_mut().insert(Rendered { body, refused });
            return answer;
        }
        let bytes = axum::body::to_bytes(body, 1000).await.unwrap();
        let shown = json!({
            "sent": format!("{} {}", parts.method, parts.uri),
            "body": String::from_utf8_lossy(&bytes),
            "caller": parts.headers.get("x-caller").map(|name| name.to_str().unwrap()),
            "length": parts.headers.get(header::CONTENT_LENGTH).is_some(),
            "responses": ["a", "b"],
        });
        axum::Json(shown).into_response()
    };
    TestServer::new(layer(Router::new().fallback(handler)))
}

async fn sent(refused: Vec<(usize, Value)>, path: &str) -> Value {
    let request = server(refused).post(path).add_header("x-caller", "kirk");
    let answer = request.text("{\"source\": \"a longer body\"}").await;
    answer.assert_status_ok();
    answer.json()
}

#[tokio::test]
async fn a_template_runs_as_the_search_it_makes() {
    let shown = sent(
        Vec::new(),
        "/logs/_search/template?size=9&routing=a%26b&q=x&preference=_local&sizes&scroll=1m",
    )
    .await;
    let expected = json!({
        "sent": "POST /logs/_search?routing=a%26b&preference=_local&scroll=1m",
        "body": "{\"size\":1}",
        "caller": "kirk",
        "length": false,
        "responses": ["a", "b"],
        "status": 200,
    });
    assert_eq!(shown, expected);
}

#[tokio::test]
async fn templates_that_fail_have_their_place_among_the_answers() {
    let refused = vec![(0, json!("no 0")), (2, json!("no 2")), (4, json!("no 4"))];
    let shown = sent(refused, "/_msearch/template").await;
    assert_eq!(
        shown["responses"],
        json!(["no 0", "a", "no 2", "b", "no 4"])
    );
    assert_eq!(shown["status"], Value::Null);
    let shown = sent(Vec::new(), "/_msearch/template").await;
    assert_eq!(shown["responses"], json!(["a", "b"]));
}

#[tokio::test]
async fn the_answer_is_filtered_and_indented_as_asked() {
    let answer = server(Vec::new())
        .get("/_search/template?filter_path=status,body&pretty")
        .await;
    assert_eq!(
        answer.text(),
        "{\n  \"body\": \"{\\\"size\\\":1}\",\n  \"status\": 200\n}\n"
    );
}

#[tokio::test]
async fn a_search_that_fails_answers_as_it_does() {
    let answer = server(Vec::new()).post("/closed/_search/template").await;
    assert_eq!(answer.status_code(), StatusCode::FORBIDDEN);
    assert_eq!(answer.text(), "closed");
}

#[rstest]
#[case::every_index("/_search/template", Some("/_search"))]
#[case::an_index("/a,b*/_search/template", Some("/a,b*/_search"))]
#[case::several("/logs/_msearch/template", Some("/logs/_msearch"))]
#[case::a_search("/logs/_search", None)]
#[case::rendered("/_render/template", None)]
#[case::a_document("/logs/_doc/template", None)]
#[case::deeper("/logs/_doc/_search/template", None)]
#[case::more("/_search/template/x", None)]
fn a_path_leads_to_its_search(#[case] path: &str, #[case] expected: Option<&str>) {
    assert_eq!(searched_path(path), expected);
}

#[test]
fn a_request_has_only_so_many_templates() {
    assert!(check_count(2, 2).is_ok());
    let expected = "Batch size 3 exceeds search.max_multi_search_template_requests limit of 2. Reduce the number of \
                    templates per request or raise the limit.";
    assert_eq!(
        check_count(3, 2).map_err(|error| error.reason),
        Err(expected.to_owned())
    );
}
