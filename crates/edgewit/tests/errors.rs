//! T-86: how each `IndexError` kind renders as an OpenSearch error. OpenSearch answers an unclassified exception such
//! as `java.io.IOException` with 500 (`ExceptionsHelper.status`) and names it `i_o_exception`
//! (`OpenSearchException.getExceptionName`).

use axum::{
    body::to_bytes,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use edgewit::error::OpenSearchError;
use edgewit_core::error::{ErrorKind, IndexError};
use rstest::rstest;
use serde_json::Value;

fn index_error(kind: ErrorKind) -> IndexError {
    match kind {
        ErrorKind::IndexNotFoundException => IndexError::not_found("logs"),
        ErrorKind::ResourceAlreadyExistsException => IndexError::already_exists("logs"),
        ErrorKind::IoException => IndexError {
            kind,
            reason: "disk full".to_owned(),
            index: None,
        },
    }
}

async fn rendered(error: IndexError) -> (StatusCode, Value) {
    let response: Response = OpenSearchError::from(error).into_response();
    let status = response.status();
    let bytes = to_bytes(response.into_body(), usize::MAX)
        .await
        .expect("body is readable");
    let body = serde_json::from_slice(&bytes).expect("body is JSON");
    (status, body)
}

#[rstest]
#[case::not_found(ErrorKind::IndexNotFoundException, StatusCode::NOT_FOUND)]
#[case::already_exists(ErrorKind::ResourceAlreadyExistsException, StatusCode::BAD_REQUEST)]
#[case::io(ErrorKind::IoException, StatusCode::INTERNAL_SERVER_ERROR)]
#[tokio::test]
async fn t086_ac1_status_and_reason(#[case] kind: ErrorKind, #[case] expected: StatusCode) {
    let error = index_error(kind);
    let reason = error.reason.clone();

    let (status, body) = rendered(error).await;

    assert_eq!(status, expected);
    assert_eq!(body["status"], expected.as_u16());
    assert_eq!(body["error"]["reason"], reason.as_str());
}

#[rstest]
#[case::not_found(ErrorKind::IndexNotFoundException, "index_not_found_exception")]
#[case::already_exists(
    ErrorKind::ResourceAlreadyExistsException,
    "resource_already_exists_exception"
)]
#[case::io(ErrorKind::IoException, "i_o_exception")]
#[tokio::test]
async fn t086_ac2_error_type(#[case] kind: ErrorKind, #[case] expected: &str) {
    let (_, body) = rendered(index_error(kind)).await;

    assert_eq!(body["error"]["type"], expected);
    assert_eq!(body["error"]["root_cause"][0]["type"], expected);
}
