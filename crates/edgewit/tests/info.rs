//! `GET /` and `HEAD /` served in-process by `edgewit::app(catalog)` (ADR 0001).

mod common;

use axum::http::{Method, StatusCode, header::CONTENT_TYPE};
use common::{AppServer, server};
use edgewit_testkit_snapshot::redacting;
use insta::assert_json_snapshot;
use rstest::rstest;
use serde_json::Value;

/// The OpenSearch version Edgewit reports (spec §1, `OPENSEARCH_VERSION` in CI).
const OPENSEARCH_VERSION: &str = "3.10.1";

#[rstest]
#[tokio::test]
async fn ac1_get_root_returns_opensearch_cluster_info(server: AppServer) {
    let response = server.get("/").await;

    assert_eq!(response.status_code(), StatusCode::OK);
    let content_type = response.header(CONTENT_TYPE);
    assert!(
        content_type
            .to_str()
            .unwrap()
            .starts_with("application/json"),
        "Content-Type was {content_type:?}"
    );
    let body: Value = response.json();
    assert_eq!(
        body["tagline"],
        "The OpenSearch Project: https://opensearch.org/"
    );
    assert_eq!(body["version"]["distribution"], "opensearch");
    assert_eq!(body["version"]["number"], OPENSEARCH_VERSION);
    assert!(body["version"]["build_snapshot"].is_boolean());
    // AC1 only requires these to be strings; build metadata also changes with the commit.
    redacting(&[
        ".cluster_uuid",
        ".version.build_type",
        ".version.build_hash",
        ".version.build_date",
        ".version.lucene_version",
    ])
    .bind(|| {
        assert_json_snapshot!(body, @r#"
    {
      "cluster_name": "edgewit",
      "cluster_uuid": "[string]",
      "name": "edgewit",
      "tagline": "The OpenSearch Project: https://opensearch.org/",
      "version": {
        "build_date": "[string]",
        "build_hash": "[string]",
        "build_snapshot": false,
        "build_type": "[string]",
        "distribution": "opensearch",
        "lucene_version": "[string]",
        "minimum_index_compatibility_version": "2.0.0",
        "minimum_wire_compatibility_version": "2.19.0",
        "number": "3.10.1"
      }
    }
    "#);
    });
}

/// OpenSearch 3.10.1's values, as the oracle reports them (spec §1, T-43 AC1).
#[rstest]
#[tokio::test]
async fn t43_ac2_get_root_reports_reference_compatibility_versions(server: AppServer) {
    let response = server.get("/").await;

    assert_eq!(response.status_code(), StatusCode::OK);
    let body: Value = response.json();
    assert_eq!(
        body["version"]["minimum_wire_compatibility_version"],
        "2.19.0"
    );
    assert_eq!(
        body["version"]["minimum_index_compatibility_version"],
        "2.0.0"
    );
    redacting(&[
        ".build_type",
        ".build_hash",
        ".build_date",
        ".lucene_version",
    ])
    .bind(|| {
        assert_json_snapshot!(body["version"], @r#"
    {
      "build_date": "[string]",
      "build_hash": "[string]",
      "build_snapshot": false,
      "build_type": "[string]",
      "distribution": "opensearch",
      "lucene_version": "[string]",
      "minimum_index_compatibility_version": "2.0.0",
      "minimum_wire_compatibility_version": "2.19.0",
      "number": "3.10.1"
    }
    "#);
    });
}

#[rstest]
#[tokio::test]
async fn ac2_get_root_identifies_edgewit(server: AppServer) {
    let body: Value = server.get("/").await.json();

    assert_eq!(body["name"], "edgewit");
    assert_eq!(body["cluster_name"], "edgewit");
    for pointer in [
        "/cluster_uuid",
        "/version/build_type",
        "/version/build_hash",
        "/version/build_date",
        "/version/lucene_version",
    ] {
        let value = body.pointer(pointer).and_then(Value::as_str);
        assert!(
            value.is_some_and(|s| !s.is_empty()),
            "{pointer} must be a non-empty string in {body}"
        );
    }
    let build_date = body["version"]["build_date"].as_str().unwrap();
    assert!(
        chrono::DateTime::parse_from_rfc3339(build_date).is_ok(),
        "build_date {build_date} is not an ISO 8601 date-time"
    );
}

#[rstest]
#[tokio::test]
async fn ac3_head_root_returns_200_with_empty_body(server: AppServer) {
    let response = server.method(Method::HEAD, "/").await;

    assert_eq!(response.status_code(), StatusCode::OK);
    assert!(response.as_bytes().is_empty());
}

#[rstest]
#[tokio::test]
async fn ac6_root_pretty_is_multiline_json_with_same_version(server: AppServer) {
    let plain: Value = server.get("/").await.json();

    let response = server.get("/?pretty").await;
    assert_eq!(response.status_code(), StatusCode::OK);
    let text = response.text();
    let pretty: Value = serde_json::from_str(&text).unwrap();

    assert!(
        text.trim().lines().count() > 1,
        "?pretty body is one line: {text}"
    );
    assert_eq!(pretty["version"]["number"], OPENSEARCH_VERSION);
    assert_eq!(pretty["version"]["number"], plain["version"]["number"]);
}

/// F2: like OpenSearch's `Booleans.parseBoolean`, `pretty` accepts only empty, `true` or `false` (case-sensitive).
#[rstest]
#[case::yes("yes")]
#[case::upper_true("TRUE")]
#[case::one("1")]
#[tokio::test]
async fn f2_root_pretty_rejects_non_boolean_value(server: AppServer, #[case] value: &str) {
    let response = server.get(&format!("/?pretty={value}")).await;

    assert_eq!(
        response.status_code(),
        StatusCode::BAD_REQUEST,
        "?pretty={value}"
    );
}

/// F3: `?pretty=true` gives multi-line JSON and `?pretty=false` compact JSON. When `pretty` repeats, the last
/// value wins. (No case for an absent `pretty`: OpenSearch pretty-prints `GET /` by default; that gap is reported.)
#[rstest]
#[case::f3b_true("?pretty=true", true)]
#[case::f3c_false("?pretty=false", false)]
#[case::last_false_wins("?pretty=true&pretty=false", false)]
#[case::last_true_wins("?pretty=false&pretty=true", true)]
#[tokio::test]
async fn f3_root_pretty_value_sets_layout(
    server: AppServer,
    #[case] query: &str,
    #[case] multiline: bool,
) {
    let response = server.get(&format!("/{query}")).await;
    assert_eq!(response.status_code(), StatusCode::OK, "/{query}");
    let text = response.text();
    let body: Value = serde_json::from_str(&text).unwrap();

    assert_eq!(
        text.trim_end().contains('\n'),
        multiline,
        "/{query} body: {text}"
    );
    assert_eq!(body["version"]["number"], OPENSEARCH_VERSION);
}

#[rstest]
#[tokio::test]
async fn a_browser_gets_an_icon(server: AppServer) {
    let response = server.get("/favicon.ico").await;

    assert_eq!(response.status_code(), StatusCode::OK);
    assert_eq!(response.header(CONTENT_TYPE), "image/x-icon");
    // What a file of icons starts with: a zero, the kind 1, and how many there are.
    assert!(response.as_bytes().starts_with(&[0, 0, 1, 0, 2, 0]));
}
