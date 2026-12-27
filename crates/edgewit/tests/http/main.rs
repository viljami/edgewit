//! `GET /_edgewit/openapi.json` served in-process by `edgewit::app(catalog)` (T-007, ADR 0004).

#[path = "../common/mod.rs"]
mod common;
mod routes;

use std::collections::{BTreeMap, BTreeSet};

use axum::http::{StatusCode, header::CONTENT_TYPE};
use axum_test::TestResponse;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::Value;

/// The HTTP methods an `OpenAPI` path item may list. Other keys (`summary`, `parameters`, …) are not methods.
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

const OPENAPI_PATH: &str = "/_edgewit/openapi.json";

fn content_type(response: &TestResponse) -> String {
    response
        .maybe_header(CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned())
        .unwrap_or_default()
}

fn methods_of(path_item: &Value) -> BTreeSet<&str> {
    path_item
        .as_object()
        .unwrap_or_else(|| panic!("path item is not an object: {path_item}"))
        .keys()
        .map(String::as_str)
        .filter(|key| METHODS.contains(key))
        .collect()
}

#[rstest]
#[tokio::test]
async fn t001_ac25_openapi_lists_exactly_the_routes(server: AppServer) {
    let response = server.get(OPENAPI_PATH).await;

    assert_eq!(response.status_code(), StatusCode::OK);
    let content_type = content_type(&response);
    assert!(
        content_type.starts_with("application/json"),
        "Content-Type was {content_type:?}"
    );
    let body: Value = response.json();
    let version = body["openapi"].as_str().unwrap_or_default();
    assert!(
        version.starts_with("3.1"),
        "openapi was {:?}",
        body["openapi"]
    );

    let paths = body["paths"]
        .as_object()
        .unwrap_or_else(|| panic!("paths is not an object in {body}"));
    let listed: BTreeMap<&str, BTreeSet<&str>> = paths
        .iter()
        .map(|(path, item)| (path.as_str(), methods_of(item)))
        .collect();
    let expected = routes::ROUTES
        .iter()
        .chain(routes::plugins::ROUTES)
        .map(|(path, methods)| (*path, methods.iter().copied().collect()));
    assert_eq!(listed, expected.collect::<BTreeMap<_, _>>());
}
