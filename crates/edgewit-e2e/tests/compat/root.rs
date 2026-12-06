//! `GET /` and `HEAD /`: OpenSearch's cluster information API.
//! <https://docs.opensearch.org/3.10/api-reference/cluster-api/info/>

use edgewit_e2e::{base_url, opensearch_version};
use insta::assert_json_snapshot;
use reqwest::StatusCode;
use rstest::rstest;
use serde_json::Value;

use crate::{
    response::{assert_json_content_type, get},
    snapshot::redacting,
};

/// Fields whose value depends on the deployment or the engine build, not on the API: node and cluster identity,
/// build metadata, and the Lucene and wire/index compatibility versions (Edgewit has no Lucene and reports its own).
const DEPLOYMENT_FIELDS: &[&str] = &[
    ".name",
    ".cluster_name",
    ".cluster_uuid",
    ".version.build_type",
    ".version.build_hash",
    ".version.build_date",
    ".version.lucene_version",
    ".version.minimum_wire_compatibility_version",
    ".version.minimum_index_compatibility_version",
];

/// The body of `GET /{query}` as text, after checking for a 200.
async fn root_text(query: &str) -> String {
    let response = get(&format!("/{query}")).await;
    assert_eq!(response.status(), StatusCode::OK, "/{query}");
    response.text().await.unwrap()
}

#[tokio::test]
async fn t001_ac1_get_root_returns_opensearch_cluster_info() {
    let response = get("/").await;

    assert_eq!(response.status(), StatusCode::OK);
    assert_json_content_type(&response);
    let body: Value = response.json().await.unwrap();
    assert_eq!(
        body["tagline"],
        "The OpenSearch Project: https://opensearch.org/"
    );
    assert_eq!(body["version"]["distribution"], "opensearch");
    assert_eq!(body["version"]["number"], opensearch_version().as_str());
    assert!(
        body["version"]["build_snapshot"].is_boolean(),
        "version.build_snapshot must be a bool in {body}"
    );
    redacting(DEPLOYMENT_FIELDS).bind(|| assert_json_snapshot!("t001_ac1_cluster_info", body));
}

#[tokio::test]
async fn t001_ac3_head_root_returns_200_with_empty_body() {
    let response = reqwest::Client::new()
        .head(format!("{}/", base_url()))
        .send()
        .await
        .unwrap();

    assert_eq!(response.status(), StatusCode::OK);
    assert!(response.bytes().await.unwrap().is_empty());
}

#[tokio::test]
async fn t001_ac6_root_pretty_is_multiline_json_with_same_version() {
    let plain: Value = serde_json::from_str(&root_text("").await).unwrap();

    let text = root_text("?pretty").await;
    let pretty: Value = serde_json::from_str(&text).unwrap();

    assert!(
        text.trim().lines().count() > 1,
        "?pretty body is one line: {text}"
    );
    assert!(plain["version"]["number"].is_string());
    assert_eq!(pretty["version"]["number"], plain["version"]["number"]);
}

/// F2: OpenSearch parses `pretty` with `Booleans.parseBoolean`: only an empty value, `true` or `false` are allowed,
/// case-sensitive; anything else is a 400. The error body shape is T-003/T-004's.
#[rstest]
#[case::yes("yes")]
#[case::upper_true("TRUE")]
#[case::one("1")]
#[tokio::test]
async fn f2_root_pretty_rejects_non_boolean_value(#[case] value: &str) {
    let response = get(&format!("/?pretty={value}")).await;

    assert_eq!(
        response.status(),
        StatusCode::BAD_REQUEST,
        "?pretty={value}"
    );
    let body: Value = response.json().await.unwrap();
    insta::with_settings!({ snapshot_suffix => value }, {
        assert_json_snapshot!("f2_root_pretty_rejects_non_boolean_value", body);
    });
}

/// F3: `?pretty=true` gives multi-line JSON and `?pretty=false` compact JSON. When `pretty` repeats, the last
/// value wins. (No case for an absent `pretty`: OpenSearch pretty-prints `GET /` by default; that gap is reported.)
#[rstest]
#[case::f3b_true("?pretty=true", true)]
#[case::f3c_false("?pretty=false", false)]
#[case::last_false_wins("?pretty=true&pretty=false", false)]
#[case::last_true_wins("?pretty=false&pretty=true", true)]
#[tokio::test]
async fn f3_root_pretty_value_sets_layout(#[case] query: &str, #[case] multiline: bool) {
    let text = root_text(query).await;
    let body: Value = serde_json::from_str(&text).unwrap();

    assert_eq!(
        text.trim_end().contains('\n'),
        multiline,
        "/{query} body: {text}"
    );
    assert_eq!(body["version"]["number"], opensearch_version().as_str());
}
