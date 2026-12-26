use axum::{
    Router,
    body::{Body, to_bytes},
    extract::Request,
    http::{Method, header},
};
use rstest::rstest;
use tower::ServiceExt;

use super::{layer, reads};

/// What the router behind the layer gets of `request`: the URL, the content type and the body.
async fn behind(request: Request) -> (u16, String) {
    let echo = Router::new().fallback(async |request: Request| {
        let uri = request.uri().to_string();
        let kind = request.headers().get(header::CONTENT_TYPE).cloned();
        let kind = kind.map(|kind| kind.to_str().unwrap().to_owned());
        let body = to_bytes(request.into_body(), usize::MAX).await.unwrap();
        let body = String::from_utf8(body.to_vec()).unwrap();
        format!("{uri} {} {body}", kind.unwrap_or_default())
    });
    let answer = layer(echo).oneshot(request).await.unwrap();
    let status = answer.status().as_u16();
    let body = to_bytes(answer.into_body(), usize::MAX).await.unwrap();
    (status, String::from_utf8(body.to_vec()).unwrap())
}

fn get(uri: &str, body: &'static str) -> Request {
    Request::get(uri).body(Body::from(body)).unwrap()
}

#[rstest]
#[case::a_body(
    "/a/_search?size=1&source=%7B%22a%22%3A1%7D&source_content_type=application/json&pretty",
    "/a/_search?size=1&pretty application/json {\"a\":1}"
)]
#[case::last_one(
    "/_search?source=a&source=b&source_content_type=Application/X-NDJSON",
    "/_search Application/X-NDJSON b"
)]
#[case::none(
    "/_search?source_content_type=application/json",
    "/_search?source_content_type=application/json  "
)]
#[case::another_api(
    "/a?source=b&source_content_type=application/json",
    "/a?source=b&source_content_type=application/json  "
)]
#[tokio::test]
async fn a_body_in_the_url(#[case] uri: &str, #[case] expected: &str) {
    let (status, found) = behind(get(uri, "")).await;
    assert_eq!((status, found.as_str()), (200, expected));
}

#[tokio::test]
async fn a_request_with_a_body_keeps_it() {
    let uri = "/_search?source=b&source_content_type=application/json";
    let (_, found) = behind(get(uri, "{}")).await;
    assert_eq!(found, format!("{uri}  {{}}"));
}

#[rstest]
#[case::no_type(
    "source=b",
    500,
    "source and source_content_type parameters are required"
)]
#[case::unknown_type(
    "source=b&source_content_type=text/plain",
    500,
    "Unknown value for source_content_type [text/plain]"
)]
#[case::no_media_type(
    "source=b&source_content_type=x",
    400,
    "invalid Content-Type header [x]"
)]
#[tokio::test]
async fn refusals(#[case] query: &str, #[case] status: u16, #[case] reason: &str) {
    let (found, body) = behind(get(&format!("/_search?{query}"), "")).await;
    assert_eq!(found, status);
    assert!(body.contains(&format!(r#""reason":"{reason}""#)), "{body}");
}

#[rstest]
#[case(
    "GET POST",
    "_search _count _msearch _mget _analyze _field_caps _update_by_query _delete_by_query _mtermvectors"
)]
#[case(
    "GET POST",
    "_validate/query _explain/1 _termvectors/1 _termvectors _search/template _msearch/template"
)]
#[case(
    "GET POST",
    "_render/template _render/template/a _ingest/pipeline/_simulate _ingest/pipeline/a/_simulate"
)]
#[case(
    "GET POST",
    "_cluster/allocation/explain _plugins/_asynchronous_search"
)]
#[case("GET POST DELETE", "_search/scroll _search/scroll/a")]
#[case("PUT", "_ingest/pipeline/a _search/pipeline/a")]
#[case("DELETE", "_search/point_in_time")]
#[case(
    "",
    "_bulk _doc/1 _mapping _settings _update/1 _aliases _reindex _search/point_in_time/_all _cat/indices _cluster/settings"
)]
fn apis_that_read_it(#[case] methods: &str, #[case] paths: &str) {
    for path in paths.split(' ') {
        for path in [format!("/{path}"), format!("/a/{path}/")] {
            for method in ["GET", "POST", "PUT", "DELETE"] {
                let found = reads(&Method::from_bytes(method.as_bytes()).unwrap(), &path);
                assert_eq!(found, methods.contains(method), "{method} {path}");
            }
        }
    }
}
