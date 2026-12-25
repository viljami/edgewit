//! The `_msearch` that an evaluation sends, and what comes back. The scores are in the tests of `edgewit-core`.

use axum::{
    Router,
    extract::Request,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use axum_test::TestServer;
use edgewit_core::{rank_eval::RankEval, scripts::Scripts};
use rstest::rstest;
use serde_json::{Value, json};

use super::layer;

/// Answers a `_rank_eval` with an evaluation, and an `_msearch` with one hit whose id is what was sent. An index `closed`
/// refuses searches.
fn server() -> TestServer {
    let handler = async |request: Request| -> Response {
        let (parts, body) = request.into_parts();
        if parts.uri.path().ends_with("/_rank_eval") {
            let body = json!({
                "requests": [{"id": "a", "request": {"from": 1}, "ratings": []}],
                "metric": {"recall": {"k": 3}}, "max_concurrent_searches": 2
            });
            let scripts = Scripts::new(std::path::Path::new("/nowhere"));
            let asked = RankEval::parse(&body.to_string()).unwrap();
            let mut answer = "read".into_response();
            answer
                .extensions_mut()
                .insert(asked.evaluation(&scripts).unwrap());
            return answer;
        }
        if parts.uri.path().starts_with("/closed/") {
            return (StatusCode::FORBIDDEN, "closed").into_response();
        }
        let bytes = axum::body::to_bytes(body, 1000).await.unwrap();
        let sent = format!("{} {}", parts.uri, String::from_utf8_lossy(&bytes));
        let hits =
            json!({"hits": [{"_index": parts.headers["x-caller"].to_str().unwrap(), "_id": sent}]});
        axum::Json(json!({"responses": [{"hits": hits}]})).into_response()
    };
    TestServer::new(layer(Router::new().fallback(handler)))
}

#[rstest]
#[case::on_an_index("/logs/_rank_eval", "/logs/_msearch", "{}")]
#[case::on_every_index("/_rank_eval?pretty=true", "/_msearch", "{}")]
#[case::with_options(
    "/logs/_rank_eval?ignore_unavailable=true&search_type=dfs_query_then_fetch&human=true",
    "/logs/_msearch",
    r#"{"ignore_unavailable":"true","search_type":"dfs_query_then_fetch"}"#
)]
#[tokio::test]
async fn the_searches_are_sent_as_the_caller(
    #[case] path: &str,
    #[case] sent: &str,
    #[case] header: &str,
) {
    let answer = server().post(path).add_header("x-caller", "kirk").await;
    let text = answer.text();
    let answer: Value = serde_json::from_str(&text).unwrap();
    let body = r#"{"from":1,"size":3,"_source":false}"#;
    let id = format!("{sent}?max_concurrent_searches=2 {header}\n{body}\n");
    let hit = json!({"_index": "kirk", "_id": id});
    assert_eq!(answer["details"]["a"]["hits"][0]["hit"], hit);
    assert_eq!(text.lines().count() > 1, path.contains("pretty"));
}

#[tokio::test]
async fn only_what_the_filter_leaves_is_shown() {
    let request = server().post("/logs/_rank_eval?filter_path=metric_score");
    let answer: Value = request.add_header("x-caller", "kirk").await.json();
    assert_eq!(answer, json!({"metric_score": 0.0}));
}

#[tokio::test]
async fn a_refused_search_refuses_the_evaluation() {
    let request = server().post("/closed/_rank_eval");
    let answer = request.add_header("x-caller", "kirk").await;
    answer.assert_status(StatusCode::FORBIDDEN);
    answer.assert_text("closed");
}

#[tokio::test]
async fn other_requests_pass() {
    let request = server().post("/logs/_msearch");
    let answer: Value = request.add_header("x-caller", "kirk").await.json();
    assert_eq!(
        answer["responses"][0]["hits"]["hits"][0]["_id"],
        "/logs/_msearch "
    );
}
