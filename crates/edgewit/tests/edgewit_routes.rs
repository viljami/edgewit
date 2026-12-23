//! What `/_edgewit/openapi.json` and `/_edgewit/docs` refuse (T-30).

mod common;

use axum::http::{
    Method, StatusCode,
    header::{ALLOW, CONTENT_TYPE},
};
use common::{AppServer, server};
use rstest::rstest;
use serde_json::{Value, json};

const DOCS_PATH: &str = "/_edgewit/docs";
const OPENAPI_PATH: &str = "/_edgewit/openapi.json";

/// The structured error body for `error_type`, with `reason` in `error` and `root_cause[0]`.
fn structured_error(error_type: &str, reason: &str, status: u16) -> Value {
    json!({
        "error": {
            "root_cause": [{"type": error_type, "reason": reason}],
            "type": error_type,
            "reason": reason
        },
        "status": status
    })
}

/// T-30: the `/_edgewit` routes answer any method but GET with the structured 405 and `Allow: GET`.
#[rstest]
#[case::post_openapi(Method::POST, OPENAPI_PATH)]
#[case::post_docs(Method::POST, DOCS_PATH)]
#[case::post_docs_asset(Method::POST, "/_edgewit/docs/swagger-ui.css")]
#[case::delete_openapi(Method::DELETE, OPENAPI_PATH)]
#[tokio::test]
async fn edgewit_routes_answer_wrong_method_with_structured_405(
    server: AppServer,
    #[case] method: Method,
    #[case] path: &str,
) {
    let response = server.method(method.clone(), path).await;

    response.assert_status(StatusCode::METHOD_NOT_ALLOWED);
    assert!(
        response
            .header(CONTENT_TYPE)
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    assert_eq!(response.header(ALLOW), "GET");
    let reason =
        format!("Incorrect HTTP method for uri [{path}] and method [{method}], allowed: [GET]");
    assert_eq!(
        response.json::<Value>(),
        structured_error("method_not_allowed_exception", &reason, 405)
    );
}

/// T-30: the `/_edgewit` routes refuse an unknown query parameter with the structured 400.
#[rstest]
#[case::openapi(OPENAPI_PATH)]
#[case::docs(DOCS_PATH)]
#[case::docs_asset("/_edgewit/docs/swagger-ui.css")]
#[tokio::test]
async fn edgewit_routes_reject_unknown_parameter(server: AppServer, #[case] path: &str) {
    let response = server.get(&format!("{path}?foo=1")).await;

    response.assert_status(StatusCode::BAD_REQUEST);
    assert!(
        response
            .header(CONTENT_TYPE)
            .to_str()
            .unwrap()
            .starts_with("application/json")
    );
    let reason = format!("request [{path}] contains unrecognized parameter: [foo]");
    assert_eq!(
        response.json::<Value>(),
        structured_error("illegal_argument_exception", &reason, 400)
    );
}
