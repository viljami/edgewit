use axum::{body::Body, http::StatusCode, routing::get};
use tower::ServiceExt;

use super::*;

/// The status, the header and the text of the answer to a request with the header `sent`.
async fn answer(sent: Option<&str>) -> (StatusCode, Option<String>, String) {
    let shown = || async { current().unwrap_or_else(|| "none".to_owned()) };
    let mut request = Request::builder().uri("/");
    if let Some(sent) = sent {
        request = request.header(HEADER, sent);
    }
    let request = request.body(Body::empty()).unwrap();
    let router: Router = layer(Router::new().route("/", get(shown)));
    let response = router.oneshot(request).await.unwrap();
    let header = response.headers().get(HEADER);
    let header = header.map(|id| id.to_str().unwrap().to_owned());
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 100)
        .await
        .unwrap();
    (status, header, String::from_utf8(body.to_vec()).unwrap())
}

#[tokio::test]
async fn a_name_is_there_while_its_request_runs_and_comes_back() {
    let named = answer(Some("nightly-7")).await;
    let unnamed = answer(None).await;

    let expected = Some("nightly-7".to_owned());
    assert_eq!(named, (StatusCode::OK, expected, "nightly-7".to_owned()));
    assert_eq!(unnamed, (StatusCode::OK, None, "none".to_owned()));
    assert_eq!(current(), None);
}

/// A search runs on a thread of its own and asks other nodes for their parts.
#[tokio::test]
async fn a_name_goes_to_other_threads_and_nodes() {
    let part = || async {
        let there = tokio::task::spawn_blocking(carried(current)).await.unwrap();
        let sent = headers().get(HEADER).cloned();
        (there, sent)
    };
    let id = HeaderValue::from_static("nightly-7");
    let named = CURRENT.scope(id.clone(), part()).await;
    assert_eq!(named, (Some("nightly-7".to_owned()), Some(id)));
    assert_eq!(part().await, (None, None));
}
