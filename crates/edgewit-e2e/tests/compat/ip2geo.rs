//! `_plugins/geospatial/ip2geo/datasource` and the processor `ip2geo`, as far as no server with a database is needed: tests
//! of `edgewit` have one.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/ip2geo/>

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    index::{delete_index_quietly, unique_name},
};

const PATH: &str = "/_plugins/geospatial/ip2geo/datasource";
const ILLEGAL: &str = "illegal_argument_exception";
const INVALID: &str = "action_request_validation_exception";
const UNREAD: &str = "x_content_parse_exception";

/// An address in no network that is denied. Nothing is sent there.
const ELSEWHERE: &str = "http://8.8.8.8/manifest.json";

#[rstest]
#[case::no_address("nope", ILLEGAL, "URI is not absolute")]
#[case::no_server(
    "nope:/x",
    ILLEGAL,
    "URL provided in the datasource endpoint is malformed"
)]
#[case::nobody(
    "http://nobody.invalid/x",
    ILLEGAL,
    "host provided in the datasource endpoint is unknown"
)]
#[case::denied(
    "http://192.0.2.7/x",
    ILLEGAL,
    "given endpoint is blocked by deny list in cluster setting plugins.geospatial.ip2geo.datasource.endpoint.denylist"
)]
#[case::this_machine(
    "http://127.0.0.1/x",
    ILLEGAL,
    "given endpoint is blocked by deny list in cluster setting plugins.geospatial.ip2geo.datasource.endpoint.denylist"
)]
#[tokio::test]
async fn an_endpoint_that_may_not_be_read_is_refused(
    #[case] endpoint: &str,
    #[case] kind: &str,
    #[case] why: &str,
) {
    let name = unique_name("source");
    let expected = (400, kind.to_owned(), why.to_owned());
    let body = json!({"endpoint": endpoint}).to_string();
    for path in [format!("{PATH}/{name}"), format!("{PATH}/{name}/_settings")] {
        assert_eq!(refused("PUT", &path, Some(&body)).await, expected);
    }
}

#[rstest]
#[case::unknown_field("d", json!({"x": 5}), UNREAD, "[1:2] [put_datasource] unknown field [x]")]
#[case::character(
    "a%2Cb", json!({}), INVALID,
    "Validation Failed: 1: datasource name must not contain the following characters [ , \", *, \\, <, |, ,, >, /, ?];"
)]
#[case::start(
    "_x", json!({}), INVALID,
    "Validation Failed: 1: datasource name must not start with '_', '-', or '+';"
)]
#[case::both(
    "a:b", json!({"update_interval_in_days": 0}), INVALID,
    "Validation Failed: 1: datasource name must not contain ':';2: Update interval should be equal to or larger than 1 day;"
)]
#[tokio::test]
async fn a_wrong_datasource_is_refused(
    #[case] name: &str,
    #[case] mut body: Value,
    #[case] kind: &str,
    #[case] why: &str,
) {
    if kind == INVALID {
        body["endpoint"] = ELSEWHERE.into();
    }
    let refused = refused("PUT", &format!("{PATH}/{name}"), Some(&body.to_string())).await;
    assert_eq!(refused, (400, kind.to_owned(), why.to_owned()));
}

#[rstest]
#[case::nothing("d", json!({}), "Validation Failed: 1: no values to update;")]
#[case::no_name(
    "_d", json!({"update_interval_in_days": 0}),
    "Validation Failed: 1: no such datasource exist;2: Update interval should be equal to or larger than 1 day;"
)]
#[tokio::test]
async fn a_wrong_change_is_refused(#[case] name: &str, #[case] body: Value, #[case] why: &str) {
    let path = format!("{PATH}/{name}/_settings");
    let refused = refused("PUT", &path, Some(&body.to_string())).await;
    assert_eq!(refused, (400, INVALID.to_owned(), why.to_owned()));
}

#[tokio::test]
async fn a_datasource_that_is_not_there() {
    let name = unique_name("source");
    let path = format!("{PATH}/{name}");
    let missing = (
        404,
        "resource_not_found_exception".to_owned(),
        "no such datasource exist".to_owned(),
    );
    assert_eq!(refused("DELETE", &path, None).await, missing);
    let change = json!({"update_interval_in_days": 5}).to_string();
    // OpenSearch gives the lock on a name back only after it has answered, so that a second request for it can be early.
    let settings = format!("{PATH}/{}/_settings", unique_name("source"));
    assert_eq!(refused("PUT", &settings, Some(&change)).await, missing);
    assert_eq!(ok("GET", &path, None).await, json!({"datasources": []}));
    assert_eq!(ok("GET", PATH, None).await, json!({"datasources": []}));
}

#[tokio::test]
async fn a_pipeline_may_be_made_before_its_datasource() {
    let index = unique_name("visits");
    let pipeline = format!("/_ingest/pipeline/{index}");
    let processor = json!({"ip2geo": {"field": "ip", "datasource": index, "ignore_missing": true}});
    let body = json!({"processors": [processor]}).to_string();
    ok("PUT", &pipeline, Some(&body)).await;
    let write = format!("/{index}/_doc/1?pipeline={index}");
    let error = (
        500,
        "illegal_state_exception".to_owned(),
        "datasource does not exist".to_owned(),
    );
    assert_eq!(
        refused("PUT", &write, Some(r#"{"ip": "1.1.1.1"}"#)).await,
        error
    );
    let (status, answer) = crate::call::call("PUT", &write, Some(r#"{"ip": null}"#)).await;
    assert_eq!(status, 201, "{answer}");
    delete_index_quietly(&index).await;
    ok("DELETE", &pipeline, None).await;
}

#[rstest]
#[case::no_datasource(json!({"field": "ip"}), "[datasource] required property is missing")]
#[case::wrong_name(json!({"field": "ip", "datasource": "#"}), "[datasource] datasource name must not contain '#'")]
#[tokio::test]
async fn a_wrong_processor_is_refused(#[case] options: Value, #[case] why: &str) {
    let path = format!("/_ingest/pipeline/{}", unique_name("wrong"));
    let body = json!({"processors": [{"ip2geo": options}]}).to_string();
    let refused = refused("PUT", &path, Some(&body)).await;
    assert_eq!(refused, (400, "parse_exception".to_owned(), why.to_owned()));
}
