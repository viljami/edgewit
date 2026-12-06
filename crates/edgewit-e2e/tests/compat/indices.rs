//! `PUT /{index}`, `GET /{index}` and `HEAD /{index}`: errors for one exact name, and multi-target paths (comma lists, wildcards).
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/create-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/get-index/>
//! <https://docs.opensearch.org/3.10/api-reference/index-apis/exists/>
//!
//! Only the error fields the task specifies are asserted: OpenSearch also sends `index_uuid` and `resource.*`, which
//! Edgewit does not promise yet, so a whole-body snapshot would over-specify.

use std::collections::BTreeSet;

use reqwest::{Response, StatusCode, header::CONTENT_TYPE};
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, put_index, unique_name},
    response::{assert_json_content_type, get},
};
use edgewit_e2e::base_url;

/// With the default of one replica the single-node oracle turns yellow, which other compat tests would see.
fn green_settings() -> Value {
    json!({"settings": {"number_of_replicas": 0}})
}

async fn error_body(response: Response, status: StatusCode) -> Value {
    assert_eq!(response.status(), status);
    assert_json_content_type(&response);
    response.json().await.unwrap()
}

fn assert_error(body: &Value, error_type: &str, reason: &str, index: &str, status: u16) {
    assert_eq!(body["status"], status, "{body}");
    for (what, error) in [
        ("error", &body["error"]),
        ("root_cause[0]", &body["error"]["root_cause"][0]),
    ] {
        assert_eq!(error["type"], error_type, "{what} in {body}");
        assert_eq!(error["reason"], reason, "{what} in {body}");
        assert_eq!(error["index"], index, "{what} in {body}");
    }
}

#[tokio::test]
async fn t040_ac3_put_existing_index_is_resource_already_exists() {
    let name = unique_name("t040-ac3");
    assert_eq!(
        put_index(&name, Some(&green_settings())).await.status(),
        StatusCode::OK
    );
    let got: Value = get(&format!("/{name}")).await.json().await.unwrap();
    let uuid = got[&name]["settings"]["index"]["uuid"]
        .as_str()
        .unwrap_or_else(|| panic!("no settings.index.uuid in {got}"))
        .to_owned();

    let response = put_index(&name, None).await;

    let body = error_body(response, StatusCode::BAD_REQUEST).await;
    delete_index_quietly(&name).await;
    assert_error(
        &body,
        "resource_already_exists_exception",
        &format!("index [{name}/{uuid}] already exists"),
        &name,
        400,
    );
}

#[tokio::test]
async fn t040_ac11_get_missing_index_is_index_not_found() {
    let name = format!("{}-missing", unique_name("t040-ac11"));

    let response = get(&format!("/{name}")).await;

    let body = error_body(response, StatusCode::NOT_FOUND).await;
    assert_error(
        &body,
        "index_not_found_exception",
        &format!("no such index [{name}]"),
        &name,
        404,
    );
}

/// Creates `{prefix}-a` and `{prefix}-b` under a fresh unique prefix and returns the prefix.
async fn indices_a_and_b() -> String {
    let prefix = unique_name("t040-ac11");
    for suffix in ["a", "b"] {
        assert_eq!(
            put_index(&format!("{prefix}-{suffix}"), Some(&green_settings()))
                .await
                .status(),
            StatusCode::OK
        );
    }
    prefix
}

async fn delete_a_and_b(prefix: &str) {
    for suffix in ["a", "b"] {
        delete_index_quietly(&format!("{prefix}-{suffix}")).await;
    }
}

fn index_names(body: &Value) -> BTreeSet<String> {
    body.as_object()
        .unwrap_or_else(|| panic!("not a JSON object: {body}"))
        .keys()
        .cloned()
        .collect()
}

#[rstest]
#[case::comma_list("{p}-a,{p}-b", &["a", "b"])]
#[case::wildcard("{p}-*", &["a", "b"])]
#[case::wildcard_matching_nothing("{p}-zzz*", &[])]
#[tokio::test]
async fn t040_ac11_get_multi_target_returns_matching_indices(
    #[case] expression: &str,
    #[case] expected_suffixes: &[&str],
) {
    let prefix = indices_a_and_b().await;

    let response = get(&format!("/{}", expression.replace("{p}", &prefix))).await;

    let status = response.status();
    let body: Value = response.json().await.unwrap();
    delete_a_and_b(&prefix).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let expected: BTreeSet<String> = expected_suffixes
        .iter()
        .map(|suffix| format!("{prefix}-{suffix}"))
        .collect();
    assert_eq!(index_names(&body), expected, "{body}");
}

#[tokio::test]
async fn t040_ac11_get_comma_list_with_missing_name_is_index_not_found() {
    let prefix = indices_a_and_b().await;
    let missing = format!("{prefix}-missing");

    let response = get(&format!("/{prefix}-a,{missing}")).await;

    let status = response.status();
    assert_json_content_type(&response);
    let body: Value = response.json().await.unwrap();
    delete_a_and_b(&prefix).await;
    assert_eq!(status, StatusCode::NOT_FOUND, "{body}");
    assert_error(
        &body,
        "index_not_found_exception",
        &format!("no such index [{missing}]"),
        &missing,
        404,
    );
}

async fn head(path: &str) -> Response {
    reqwest::Client::new()
        .head(format!("{}{path}", base_url()))
        .send()
        .await
        .unwrap()
}

/// One test for the whole criterion, not one rstest case per expression: the single-name cases held before T-57, so
/// separate cases would pin old behavior as if it were new. A wildcard that matches nothing is 200, not 404: verified
/// on the oracle (task T-57).
#[tokio::test]
async fn t040_ac12_head_reports_whether_targets_exist() {
    let prefix = indices_a_and_b().await;
    let mut seen = Vec::new();
    for expression in [
        "{p}-a",
        "{p}-missing",
        "{p}-a,{p}-missing",
        "{p}-*",
        "{p}-zzz*",
        "_all",
    ] {
        let response = head(&format!("/{}", expression.replace("{p}", &prefix))).await;
        let status = response.status();
        let body = response.bytes().await.unwrap();
        seen.push((expression, status.as_u16(), body.len()));
    }
    delete_a_and_b(&prefix).await;

    assert_eq!(
        seen,
        [
            ("{p}-a", 200, 0),
            ("{p}-missing", 404, 0),
            ("{p}-a,{p}-missing", 404, 0),
            ("{p}-*", 200, 0),
            ("{p}-zzz*", 200, 0),
            ("_all", 200, 0),
        ],
        "(expression, status, body length)"
    );
}

/// Creates `{prefix}-a` under a fresh unique prefix for the T-99 criteria and returns the index name.
async fn index_a() -> String {
    let name = format!("{}-a", unique_name("t099"));
    assert_eq!(
        put_index(&name, Some(&green_settings())).await.status(),
        StatusCode::OK
    );
    name
}

/// Status, `Content-Type` and body length of `HEAD path`.
async fn head_outcome(path: &str) -> (u16, Option<String>, usize) {
    let response = head(path).await;
    let status = response.status().as_u16();
    let content_type = response
        .headers()
        .get(CONTENT_TYPE)
        .map(|value| value.to_str().unwrap().to_owned());
    let body = response.bytes().await.unwrap();
    (status, content_type, body.len())
}

/// Exact header value, as the 3.10.1 oracle sends it (task T-99).
#[tokio::test]
async fn t099_ac1_head_existing_index_sends_json_content_type() {
    let name = index_a().await;

    let outcome = head_outcome(&format!("/{name}")).await;

    delete_index_quietly(&name).await;
    assert_eq!(
        outcome,
        (200, Some("application/json; charset=UTF-8".to_owned()), 0),
        "(status, Content-Type, body length)"
    );
}

#[tokio::test]
async fn t099_ac2_head_with_non_boolean_pretty_is_400_without_body() {
    let name = index_a().await;

    let (status, _, body_len) = head_outcome(&format!("/{name}?pretty=bogus")).await;

    delete_index_quietly(&name).await;
    assert_eq!((status, body_len), (400, 0), "(status, body length)");
}

#[rstest]
#[case::bare("pretty")]
#[case::true_("pretty=true")]
#[case::false_("pretty=false")]
#[tokio::test]
async fn t099_ac3_head_with_boolean_pretty_is_200_without_body(#[case] query: &str) {
    let name = index_a().await;

    let (status, _, body_len) = head_outcome(&format!("/{name}?{query}")).await;

    delete_index_quietly(&name).await;
    assert_eq!((status, body_len), (200, 0), "(status, body length)");
}
