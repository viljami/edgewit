//! Prometheus servers as data sources of PPL, as OpenSearch 3.10.1's SQL plugin refuses them. It makes one only with a master
//! key in its configuration, which the OpenSearch of these tests does not have: Edgewit's own tests read metrics.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/ppl/admin/datasources/>

use std::time::Duration;

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::Value;

use crate::{call::call, refused_definitions::told};

const SOURCES: &str = "/_plugins/_query/_datasources";

/// The answer to a request, asked again while OpenSearch makes the index of its sources: of the first requests some find
/// that another made it meanwhile, and some that it has not started.
async fn answered(method: &str, path: &str, body: Option<&str>) -> (StatusCode, Value) {
    for _ in 0..100 {
        let (status, answer) = call(method, path, body).await;
        let said = answer.to_string();
        let is_early = said.contains("all shards failed")
            || said.contains("index [.ql-datasources/") && said.contains("already exists");
        if !is_early || !status.is_server_error() {
            return (status, answer);
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    panic!("{method} {path}: the index of the sources does not start");
}

/// The status and the error of a request: its kind and text, in the shape of the plugin or of the server.
async fn refused(method: &str, path: &str, body: Option<&str>) -> String {
    let (status, answer) = answered(method, path, body).await;
    let error = &answer["error"];
    let said = match &error["details"] {
        Value::String(details) => format!(
            "{}: {}: {details}",
            error["reason"].as_str().unwrap_or_default(),
            error["type"].as_str().unwrap_or_default()
        ),
        _ => told(error),
    };
    format!("{} {said}", status.as_u16())
}

#[rstest]
#[case::no_body(None, "400 parse_exception request body is required")]
#[case::a_list(
    Some("[]"),
    "400 parsing_exception@1:1 Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]"
)]
#[case::nothing(
    Some("{}"),
    "400 illegal_argument_exception Datasource configuration error: name, connector cannot be null or empty."
)]
#[case::no_connector(
    Some(r#"{"name": "x"}"#),
    "400 illegal_argument_exception Datasource configuration error: connector cannot be null or empty."
)]
#[case::another_field(
    Some(r#"{"nope": 1}"#),
    "400 illegal_argument_exception Unknown field: nope"
)]
#[case::a_name_with_a_space(
    Some(r#"{"name": "a b", "connector": "prometheus", "properties": {"prometheus.uri": "http://127.0.0.1:9"}}"#),
    "400 illegal_argument_exception DataSource Name: a b contains illegal characters. Allowed characters: a-zA-Z0-9_-*@."
)]
#[case::another_connector(
    Some(r#"{"name": "x", "connector": "mysql", "properties": {}}"#),
    "400 illegal_argument_exception No DataSourceType with name mysql found"
)]
#[case::an_index_of_results(
    Some(r#"{"name": "x", "connector": "prometheus", "properties": {}, "resultIndex": "a"}"#),
    "400 illegal_argument_exception Result index must start with query_execution_result"
)]
#[case::the_own_name(
    Some(r#"{"name": "@opensearch", "connector": "prometheus", "properties": {"prometheus.uri": "http://127.0.0.1:9"}}"#),
    "400 Invalid Request: ActionRequestValidationException: Validation Failed: 1: Not allowed to create datasource with \
     name : @opensearch;"
)]
#[case::no_address(
    Some(r#"{"name": "x", "connector": "prometheus", "properties": {}}"#),
    "400 Invalid Request: IllegalArgumentException: Missing [prometheus.uri] fields in the connector properties."
)]
#[case::no_password(
    Some(
        r#"{"name": "x", "connector": "prometheus", "properties": {"prometheus.uri": "http://127.0.0.1:9",
            "prometheus.auth.type": "basicauth", "prometheus.auth.username": "test-user"}}"#
    ),
    "400 Invalid Request: IllegalArgumentException: Missing [prometheus.auth.password] fields in the connector properties."
)]
#[case::another_login(
    Some(
        r#"{"name": "x", "connector": "prometheus", "properties": {"prometheus.uri": "http://127.0.0.1:9",
            "prometheus.auth.type": "nope"}}"#
    ),
    "400 Invalid Request: IllegalArgumentException: AUTH Type : nope is not supported with Prometheus Connector"
)]
#[tokio::test]
async fn a_source_that_cannot_be_is_refused(#[case] body: Option<&str>, #[case] expected: &str) {
    assert_eq!(refused("POST", SOURCES, body).await, expected);
}

#[rstest]
#[case::replace(
    "PUT",
    r#"{"name": "nope", "connector": "prometheus", "properties": {"prometheus.uri": "http://127.0.0.1:9"}}"#,
    "Datasource with name: nope doesn't exist"
)]
#[case::change(
    "PATCH",
    r#"{"name": "nope", "description": "a"}"#,
    "DataSource with name nope doesn't exist."
)]
#[tokio::test]
async fn a_source_that_is_missing_cannot_change(
    #[case] method: &str,
    #[case] body: &str,
    #[case] expected: &str,
) {
    let why = "404 There was internal problem at backend: DataSourceNotFoundException";

    assert_eq!(
        refused(method, SOURCES, Some(body)).await,
        format!("{why}: {expected}")
    );
}

#[rstest]
#[case::no_body(None, "OpenSearchParseException: request body is required")]
#[case::no_query(Some("{}"), "IllegalArgumentException: Query is required")]
#[case::no_language(
    Some(r#"{"query": "up"}"#),
    "IllegalArgumentException: Language type is required"
)]
#[case::another_language(
    Some(r#"{"query": "up", "language": "nope"}"#),
    "IllegalArgumentException: Error while parsing the direct query request: Invalid languageType: nope"
)]
#[case::no_options(
    Some(r#"{"query": "up", "language": "promql"}"#),
    "IllegalArgumentException: Prometheus options are required for PROMQL queries"
)]
#[case::no_time(
    Some(r#"{"query": "up", "language": "promql", "options": {"queryType": "instant"}}"#),
    "IllegalArgumentException: Time parameter is required for instant queries"
)]
#[case::no_step(
    Some(r#"{"query": "up", "language": "promql", "options": {"queryType": "range", "start": "1", "end": "2"}}"#),
    "IllegalArgumentException: Step parameter is required for range queries"
)]
#[case::the_end_first(
    Some(r#"{"query": "up", "language": "promql", "options": {"queryType": "range", "start": "2", "end": "1", "step": "1"}}"#),
    "IllegalArgumentException: End time must be after start time"
)]
#[tokio::test]
async fn promql_needs_its_times(#[case] body: Option<&str>, #[case] expected: &str) {
    let path = "/_plugins/_directquery/_query/nope";

    assert_eq!(
        refused("POST", path, body).await,
        format!("400 Invalid Request: {expected}")
    );
}

#[rstest]
#[case::missing("nope", "Data source does not exist: nope")]
#[case::its_own_data("@opensearch", "Unsupported data source type: OPENSEARCH")]
#[tokio::test]
async fn what_is_no_prometheus_has_no_labels(#[case] source: &str, #[case] expected: &str) {
    let path = format!("/_plugins/_directquery/_resources/{source}/api/v1/labels");

    assert_eq!(
        refused("GET", &path, None).await,
        format!("400 Invalid Request: DataSourceClientException: {expected}")
    );
}
