use std::sync::atomic::{AtomicUsize, Ordering};

use axum::{body::to_bytes, http::StatusCode, routing::any};
use rstest::rstest;
use tower::ServiceExt;

use super::*;

/// A router that reads the whole body and answers its length, or a 400 when the body breaks off.
fn app(pressure: &Arc<Pressure>) -> Router {
    let read = any(|body: Body| async move {
        match to_bytes(body, usize::MAX).await {
            Ok(bytes) => bytes.len().to_string().into_response(),
            Err(_) => StatusCode::BAD_REQUEST.into_response(),
        }
    });
    layer(Router::new().fallback_service(read), Arc::clone(pressure))
}

/// A write of `size` bytes in chunks of 10, with a `Content-Length` when `declared`.
fn write(path: &str, size: usize, declared: bool) -> Request {
    let chunks = vec!["0123456789"; size / 10];
    let body = futures_util::stream::iter(chunks.into_iter().map(Ok::<_, std::io::Error>));
    let mut request = Request::new(Body::from_stream(body));
    *request.method_mut() = Method::POST;
    *request.uri_mut() = path.parse().expect("path");
    if declared {
        request
            .headers_mut()
            .insert(header::CONTENT_LENGTH, size.into());
    }
    request
}

async fn answer(app: &Router, request: Request) -> (StatusCode, String) {
    let response = app.clone().oneshot(request).await.expect("infallible");
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body");
    (status, String::from_utf8_lossy(&body).into_owned())
}

fn memory_stats(pressure: &Pressure) -> Value {
    pressure.stats()["memory"].clone()
}

#[rstest]
#[case::declared(
    true,
    "coordinating_and_primary_bytes=0, replica_bytes=0, all_bytes=0, coordinating_operation_bytes=110"
)]
#[case::chunked(
    false,
    "coordinating_and_primary_bytes=100, replica_bytes=0, all_bytes=100, coordinating_operation_bytes=10"
)]
#[tokio::test]
async fn a_write_past_the_limit_is_refused_and_gives_its_bytes_back(
    #[case] declared: bool,
    #[case] counts: &str,
) {
    let pressure = Arc::new(Pressure::new("100b"));
    let app = app(&pressure);

    let (status, body) = answer(&app, write("/i/_bulk", 100, declared)).await;
    assert_eq!((status, body.as_str()), (StatusCode::OK, "100"));
    let (status, body) = answer(&app, write("/i/_bulk", 110, declared)).await;

    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let body: Value = serde_json::from_str(&body).expect("json");
    let reason = format!(
        "rejected execution of coordinating operation [{counts}, max_coordinating_and_primary_bytes=100]"
    );
    let error = json!({"type": "rejected_execution_exception", "reason": reason});
    assert_eq!(body["status"], 429);
    assert_eq!(body["error"]["root_cause"], json!([error]));
    assert_eq!(body["error"]["reason"], error["reason"]);
    let memory = memory_stats(&pressure);
    assert_eq!(memory["current"]["all_in_bytes"], 0);
    assert_eq!(memory["total"]["coordinating_rejections"], 1);
    assert_eq!(memory["limit_in_bytes"], 100);
}

/// A client that is still sending sees a closed connection, not the answer, when the server stops reading.
#[rstest]
#[tokio::test]
async fn a_refused_body_is_read_to_its_end(#[values(true, false)] declared: bool) {
    let read = Arc::new(AtomicUsize::new(0));
    let counting = Arc::clone(&read);
    let mut request = write("/i/_bulk", 1000, declared);
    *request.body_mut() = Body::from_stream(futures_util::stream::iter(0..100).map(move |_| {
        counting.fetch_add(1, Ordering::Relaxed);
        Ok::<_, std::io::Error>("0123456789")
    }));

    let (status, _) = answer(&app(&Arc::new(Pressure::new("100b"))), request).await;

    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(read.load(Ordering::Relaxed), 100);
}

#[tokio::test]
async fn writes_in_flight_count_together_until_they_are_answered() {
    let pressure = Arc::new(Pressure::new("100b"));
    let app = app(&pressure);
    let first = Held::new(Arc::clone(&pressure), Stage::Coordinating);
    first.add(60).expect("within the limit");

    let (status, body) = answer(&app, write("/i/_doc/1", 50, true)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert!(
        body.contains("coordinating_and_primary_bytes=60, replica_bytes=0, all_bytes=60"),
        "{body}"
    );
    assert_eq!(
        memory_stats(&pressure)["current"]["coordinating_in_bytes"],
        60
    );

    drop(first);
    let (status, _) = answer(&app, write("/i/_doc/1", 50, true)).await;
    assert_eq!(status, StatusCode::OK);
    let memory = memory_stats(&pressure);
    assert_eq!(memory["current"]["coordinating_in_bytes"], 0);
    assert_eq!(memory["total"]["coordinating_in_bytes"], 110);
}

#[tokio::test]
async fn a_write_of_another_node_counts_as_primary_beside_the_clients() {
    let pressure = Arc::new(Pressure::new("100b"));
    let inner = Router::new().fallback(any(|| async { "written" }));
    let app = primary_layer(inner, Arc::clone(&pressure));
    let of_a_node = |size| {
        let mut request = write("/_bulk", size, true);
        request
            .headers_mut()
            .insert(STATE_VERSION, header::HeaderValue::from_static("7"));
        request
    };
    let client = Held::new(Arc::clone(&pressure), Stage::Coordinating);
    client.add(60).expect("within the limit");

    let (status, body) = answer(&app, of_a_node(50)).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    let reason = "rejected execution of primary operation [coordinating_and_primary_bytes=60, replica_bytes=0, \
                  all_bytes=60, primary_operation_bytes=50, max_coordinating_and_primary_bytes=100]";
    assert!(body.contains(reason), "{body}");
    // This node's own part of a client's write was counted when the client sent it.
    let (status, _) = answer(&app, write("/_bulk", 50, true)).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = answer(&app, of_a_node(40)).await;
    assert_eq!(status, StatusCode::OK);
    drop(client);
    // Alone, a write may be larger than the limit.
    let (status, _) = answer(&app, of_a_node(500)).await;
    assert_eq!(status, StatusCode::OK);

    let memory = memory_stats(&pressure);
    assert_eq!(memory["total"]["primary_in_bytes"], 540);
    assert_eq!(memory["total"]["primary_rejections"], 1);
    assert_eq!(memory["total"]["coordinating_rejections"], 0);
    assert_eq!(memory["total"]["all_in_bytes"], 600);
    assert_eq!(memory["current"]["all_in_bytes"], 0);
}

#[tokio::test]
async fn other_requests_are_not_counted() {
    let pressure = Arc::new(Pressure::new("100b"));
    let app = app(&pressure);

    let (status, _) = answer(&app, write("/i/_search", 1000, true)).await;

    assert_eq!(status, StatusCode::OK);
    assert_eq!(memory_stats(&pressure)["total"]["all_in_bytes"], 0);
}

#[rstest]
#[case(Method::POST, "/_bulk", true)]
#[case(Method::PUT, "/_bulk", true)]
#[case(Method::POST, "/i/_bulk", true)]
#[case(Method::POST, "/i/_doc", true)]
#[case(Method::PUT, "/i/_doc/1", true)]
#[case(Method::PUT, "/i/_create/1", true)]
#[case(Method::POST, "/i/_update/1", true)]
#[case(Method::POST, "/_otlp/v1/metrics", true)]
#[case(Method::POST, "/i/_otlp/v1/metrics", true)]
#[case(Method::POST, "/_prometheus/api/v1/write", true)]
#[case(Method::POST, "/i/_prometheus/api/v1/write", true)]
#[case(Method::POST, "/_otlp/v1/logs", false)]
#[case(Method::GET, "/i/_doc/1", false)]
#[case(Method::DELETE, "/i/_doc/1", false)]
#[case(Method::POST, "/i/_search", false)]
#[case(Method::POST, "/i/_update_by_query", false)]
#[case(Method::PUT, "/i", false)]
fn document_writes_are_told_by_their_path(
    #[case] method: Method,
    #[case] path: &str,
    #[case] write: bool,
) {
    assert_eq!(is_write(&method, path), write);
}

/// Through it, the handler counts what a pipeline makes of the documents.
#[rstest]
#[tokio::test]
async fn a_write_carries_what_it_counts_for(#[values(true, false)] declared: bool) {
    let pressure = Arc::new(Pressure::new("100b"));
    let split = any(|request: Request| async move {
        let held = request
            .extensions()
            .get::<Arc<Held>>()
            .cloned()
            .expect("held");
        to_bytes(request.into_body(), usize::MAX)
            .await
            .expect("body");
        let free = held.free();
        let taken = held.add(30).is_ok();
        format!("{free} {taken} {}", held.free())
    });
    let app = layer(Router::new().fallback_service(split), Arc::clone(&pressure));

    let (_, body) = answer(&app, write("/i/_bulk", 40, declared)).await;
    assert_eq!(body, "60 true 30");
    let (_, body) = answer(&app, write("/i/_bulk", 80, declared)).await;
    assert_eq!(body, "20 false 20");

    let memory = memory_stats(&pressure);
    assert_eq!(memory["current"]["coordinating_in_bytes"], 0);
    assert_eq!(memory["total"]["coordinating_rejections"], 1);
}
