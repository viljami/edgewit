//! `GET /_edgewit/openapi.json` and `GET /_edgewit/docs` served in-process by `edgewit::app(catalog)` (T-007, ADR 0004).

mod common;

use std::collections::BTreeSet;

use axum::http::{StatusCode, header::CONTENT_TYPE};
use axum_test::TestResponse;
use common::{AppServer, server};
use rstest::rstest;
use serde_json::Value;
use url::Url;

/// The HTTP methods an `OpenAPI` path item may list. Other keys (`summary`, `parameters`, …) are not methods.
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

const DOCS_PATH: &str = "/_edgewit/docs";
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
    let listed: BTreeSet<&str> = paths.keys().map(String::as_str).collect();
    assert_eq!(
        listed,
        BTreeSet::from([
            "/",
            "/_cluster/health",
            "/{index}",
            "/{index}/_mapping",
            "/_cat/indices",
            "/_cat/indices/{index}",
            OPENAPI_PATH,
            DOCS_PATH
        ])
    );
    for (path, expected) in [
        ("/", &["get", "head"][..]),
        ("/_cluster/health", &["get"][..]),
        ("/{index}", &["delete", "get", "head", "put"][..]),
        ("/{index}/_mapping", &["get", "put"][..]),
        ("/_cat/indices", &["get"][..]),
        ("/_cat/indices/{index}", &["get"][..]),
        (OPENAPI_PATH, &["get"][..]),
        (DOCS_PATH, &["get"][..]),
    ] {
        assert_eq!(
            methods_of(&paths[path]),
            expected.iter().copied().collect::<BTreeSet<_>>(),
            "methods of {path}"
        );
    }
}

/// The values of every `src=` and `href=` attribute in `html`, quoted with `"` or `'`.
fn referenced_urls(html: &str) -> Vec<String> {
    let mut urls = Vec::new();
    for attribute in ["src=", "href="] {
        for (start, _) in html.match_indices(attribute) {
            let preceded_by_space = html[..start]
                .chars()
                .next_back()
                .is_some_and(char::is_whitespace);
            let rest = &html[start + attribute.len()..];
            let Some(quote) = rest.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                continue;
            };
            if !preceded_by_space {
                continue;
            }
            let value = &rest[1..];
            let end = value
                .find(quote)
                .unwrap_or_else(|| panic!("unterminated {attribute} in {html}"));
            urls.push(value[..end].to_owned());
        }
    }
    urls
}

/// Whether `url` is a relative or root-relative path (no scheme, not protocol-relative, not a fragment).
fn is_local_path(url: &str) -> bool {
    !url.is_empty()
        && !url.starts_with('#')
        && !url.starts_with("//")
        && Url::parse(url) == Err(url::ParseError::RelativeUrlWithoutBase)
}

/// The media type an asset path's extension calls for, if the test knows it.
fn expected_content_type(path: &str) -> Option<&'static str> {
    let extension = std::path::Path::new(path)
        .extension()?
        .to_str()?
        .to_ascii_lowercase();
    match extension.as_str() {
        "js" => Some("javascript"),
        "css" => Some("text/css"),
        _ => None,
    }
}

#[rstest]
#[tokio::test]
async fn t001_ac26_docs_page_works_offline(server: AppServer) {
    let page = server.get(DOCS_PATH).await;

    assert_eq!(page.status_code(), StatusCode::OK, "GET {DOCS_PATH}");
    let page_type = content_type(&page);
    assert!(
        page_type.starts_with("text/html"),
        "Content-Type was {page_type:?}"
    );
    let html = page.text();
    let urls = referenced_urls(&html);
    assert!(!urls.is_empty(), "the page references no assets: {html}");
    for url in &urls {
        let lower = url.to_ascii_lowercase();
        assert!(
            !(lower.starts_with("http://")
                || lower.starts_with("https://")
                || url.starts_with("//")),
            "the page needs the internet for {url}"
        );
    }

    // Resolve like a browser does, against the URL the page was served from.
    let base = Url::parse(&format!("http://edgewit.invalid{DOCS_PATH}")).unwrap();
    let mut references_openapi = html.contains(OPENAPI_PATH);
    for url in urls.iter().filter(|url| is_local_path(url)) {
        let resolved = base.join(url).unwrap();
        let target = match resolved.query() {
            Some(query) => format!("{}?{query}", resolved.path()),
            None => resolved.path().to_owned(),
        };
        let asset = server.get(&target).await;
        assert_eq!(
            asset.status_code(),
            StatusCode::OK,
            "asset {url} (resolved to {target})"
        );
        assert!(
            !asset.as_bytes().is_empty(),
            "asset {url} has an empty body"
        );
        let asset_type = content_type(&asset);
        if let Some(expected) = expected_content_type(resolved.path()) {
            assert!(
                asset_type.contains(expected),
                "asset {url} has Content-Type {asset_type:?}, expected {expected}"
            );
        }
        references_openapi |= String::from_utf8_lossy(asset.as_bytes()).contains(OPENAPI_PATH);
    }
    // The spec URL may sit in the HTML or in a script it loads (Swagger UI's initializer).
    assert!(
        references_openapi,
        "neither the page nor its assets reference {OPENAPI_PATH}"
    );
}
