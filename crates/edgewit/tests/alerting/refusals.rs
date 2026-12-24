//! What is refused, with the words of OpenSearch.

use rstest::rstest;
use serde_json::{Value, json};

use super::{App, many_errors, with};

#[rstest]
#[case::name(
    "POST /_plugins/_alerting/monitors",
    Some(with(|monitor| monitor["name"] = Value::Null)),
    400,
    "Monitor name is null",
    "java.lang.IllegalArgumentException: Monitor name is null"
)]
#[case::index(
    "POST /_plugins/_alerting/monitors",
    Some(with(|monitor| monitor["inputs"][0]["search"]["indices"] = json!(["nope"]))),
    404,
    "no such index [nope]",
    "org.opensearch.index.IndexNotFoundException: no such index [nope]"
)]
#[case::change_of_nothing(
    "PUT /_plugins/_alerting/monitors/nope",
    Some(many_errors()),
    404,
    "Monitor with nope is not found",
    "org.opensearch.OpenSearchStatusException: Monitor with nope is not found"
)]
#[case::nothing_there(
    "GET /_plugins/_alerting/monitors/nope",
    None,
    404,
    "Monitor not found.",
    "org.opensearch.OpenSearchStatusException: Monitor not found."
)]
#[case::run_of_nothing(
    "POST /_plugins/_alerting/monitors/nope/_execute",
    None,
    404,
    "Can't find monitor with id: nope",
    "org.opensearch.OpenSearchStatusException: Can't find monitor with id: nope"
)]
#[tokio::test]
async fn a_bad_request_is_refused_as_in_opensearch(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] status: u16,
    #[case] reason: &str,
    #[case] cause: &str,
) {
    let app = App::start().await;
    let expected = json!({
        "error": {
            "root_cause": [{"type": "alerting_exception", "reason": reason}],
            "type": "alerting_exception",
            "reason": reason,
            "caused_by": {"type": "exception", "reason": cause},
        },
        "status": status,
    });
    assert_eq!(app.call(request, body).await.1, expected);
}

#[rstest]
#[case::no_body(
    "POST /_plugins/_alerting/monitors",
    None,
    "parse_exception",
    "request body is required"
)]
#[case::no_query(
    "GET /_plugins/_alerting/monitors/_search",
    None,
    "parse_exception",
    "request body or source parameter is required"
)]
#[case::removal_of_nothing(
    "DELETE /_plugins/_alerting/monitors/nope",
    None,
    "status_exception",
    "Monitor with nope is not found"
)]
#[case::no_alert(
    "POST /_plugins/_alerting/monitors/x/_acknowledge/alerts",
    Some(json!({"alerts": []})),
    "illegal_argument_exception",
    "You must provide at least one alert id."
)]
#[case::unknown_parameter(
    "GET /_plugins/_alerting/monitors/alerts?zz=1",
    None,
    "illegal_argument_exception",
    "request [/_plugins/_alerting/monitors/alerts] contains unrecognized parameter: [zz]"
)]
#[tokio::test]
async fn other_refusals_have_the_types_of_opensearch(
    #[case] request: &str,
    #[case] body: Option<Value>,
    #[case] kind: &str,
    #[case] reason: &str,
) {
    let app = App::start().await;
    let (_, answer) = app.call(request, body).await;
    let error = &answer["error"];
    assert_eq!(
        (&error["type"], &error["reason"]),
        (&json!(kind), &json!(reason)),
        "{answer}"
    );
}

/// The job reads the monitors every second, so they cannot be of any size.
#[tokio::test]
async fn all_monitors_together_have_a_limit() {
    let app = App::start().await;
    let monitors = "POST /_plugins/_alerting/monitors";
    let sized = |megabytes: usize| {
        let notes = "x".repeat(megabytes << 20);
        with(|monitor| monitor["ui_metadata"] = json!({ "notes": notes }))
    };
    let (_, first) = app.call(monitors, Some(sized(6))).await;
    let id = first["_id"].as_str().expect("an id");
    let (_, answer) = app.call(monitors, Some(sized(6))).await;
    let reason = "All monitors together would have more than 10485760 bytes";
    assert_eq!(answer["error"]["reason"], json!(reason));

    let update = format!("PUT /_plugins/_alerting/monitors/{id}");
    let (_, answer) = app.call(&update, Some(sized(1))).await;
    assert_eq!(answer["_version"], json!(2), "{answer}");
    let (_, answer) = app.call(monitors, Some(sized(6))).await;
    assert_eq!(answer["_version"], json!(1));
}
