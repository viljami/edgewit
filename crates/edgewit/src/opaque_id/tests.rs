use axum::{body::Body, routing::get};
use rstest::rstest;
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
    let names = Names {
        opaque: Some(id.clone()),
        request: None,
    };
    let shown = CURRENT.scope(names, part()).await;
    assert_eq!(shown, (Some("nightly-7".to_owned()), Some(id)));
    assert_eq!(part().await, (None, None));
}

/// The status, the reason and the names that come back of a request with the headers `sent`.
async fn refused(sent: &[(&str, &str)]) -> (StatusCode, Value, Vec<Option<String>>) {
    let mut request = Request::builder().uri("/");
    for (header, name) in sent {
        request = request.header(*header, *name);
    }
    let request = request.body(Body::empty()).unwrap();
    let router: Router = layer(Router::new().route("/", get(async || axum::Json(shown()))));
    let response = router.oneshot(request).await.unwrap();
    let names = [HEADER, REQUEST].map(|header| response.headers().get(header).map(text));
    let status = response.status();
    let body = axum::body::to_bytes(response.into_body(), 1000)
        .await
        .unwrap();
    let body: Value = serde_json::from_slice(&body).unwrap();
    let said = match &body["error"] {
        Value::Null => body.clone(),
        Value::String(reason) => json!(reason),
        error => error["reason"].clone(),
    };
    (status, said, names.to_vec())
}

#[rstest]
#[case::both(&[(HEADER, "a"), (REQUEST, "b")], 200, json!({"X-Opaque-Id": "a", "X-Request-Id": "b"}))]
#[case::twice_the_same(&[(HEADER, "a"), (HEADER, "a"), (REQUEST, "b"), (REQUEST, "b")], 200, json!({"X-Opaque-Id": "a", "X-Request-Id": "b"}))]
#[case::empty_own(&[(HEADER, ""), (REQUEST, "b")], 200, json!({"X-Opaque-Id": "", "X-Request-Id": "b"}))]
#[case::two(&[(HEADER, "a"), (HEADER, "b"), (REQUEST, "b")], 400, json!("multiple values for single-valued header [X-Opaque-Id]."))]
#[case::two_of_a_proxy(&[(HEADER, "a"), (REQUEST, "b"), (REQUEST, "c")], 400, json!("multiple values for single-valued header [X-Request-Id]."))]
#[case::empty(&[(HEADER, "a"), (REQUEST, "")], 400, json!("X-Request-Id should not be null or empty"))]
#[tokio::test]
async fn both_names_come_back(
    #[case] sent: &[(&str, &str)],
    #[case] status: u16,
    #[case] expected: Value,
) {
    let (answered, said, names) = refused(sent).await;
    assert_eq!((answered.as_u16(), said), (status, expected));
    let first = |header: &str| {
        let mut names = sent.iter().filter(|(given, _)| *given == header);
        names.next().map(|(_, name)| (*name).to_owned())
    };
    assert_eq!(names, [first(HEADER), first(REQUEST)]);
}

#[rstest]
#[case::as_long(5, true)]
#[case::longer(4, false)]
fn a_request_id_has_a_length(#[case] longest: usize, #[case] fits: bool) {
    let name = HeaderValue::from_static("abcde");
    let headers = HeaderMap::from_iter([(HeaderName::from_static("x-request-id"), name)]);
    assert_eq!(check(&headers, longest).is_ok(), fits);
}
