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
        ErrorKind::IllegalArgumentException => IndexError::illegal_argument("bad value"),
        ErrorKind::IndexNotFoundException => IndexError::not_found("logs"),
        ErrorKind::InvalidIndexNameException => {
            IndexError::invalid_name("_logs", "must not start with '_'")
        }
        ErrorKind::ParseException => IndexError::parse("unknown key [foo] for create index"),
        ErrorKind::SettingsException => IndexError::settings("unknown setting [index.foo]"),
        ErrorKind::ResourceAlreadyExistsException => IndexError::already_exists("logs"),
        ErrorKind::MapperParsingException => {
            IndexError::mapper_parsing("No handler for type [nope] declared on field [f]")
        }
        ErrorKind::IoException => IndexError::from(std::io::Error::other("disk full")),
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
#[case::invalid_name(ErrorKind::InvalidIndexNameException, StatusCode::BAD_REQUEST)]
#[case::already_exists(ErrorKind::ResourceAlreadyExistsException, StatusCode::BAD_REQUEST)]
#[case::illegal_argument(ErrorKind::IllegalArgumentException, StatusCode::BAD_REQUEST)]
#[case::parse(ErrorKind::ParseException, StatusCode::BAD_REQUEST)]
#[case::mapper_parsing(ErrorKind::MapperParsingException, StatusCode::BAD_REQUEST)]
#[case::settings(ErrorKind::SettingsException, StatusCode::BAD_REQUEST)]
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

// One test for the whole mapping, not one case per kind: AC2 is a single criterion over every kind, and per-kind
// cases for the kinds that already render correctly would pass before the change.
#[tokio::test]
async fn t086_ac2_error_type() {
    let kinds = [
        ErrorKind::IndexNotFoundException,
        ErrorKind::InvalidIndexNameException,
        ErrorKind::ResourceAlreadyExistsException,
        ErrorKind::IoException,
        ErrorKind::IllegalArgumentException,
        ErrorKind::ParseException,
        ErrorKind::MapperParsingException,
        ErrorKind::SettingsException,
    ];
    let mut types = Vec::new();
    for kind in kinds {
        let (_, body) = rendered(index_error(kind)).await;
        types.push((
            body["error"]["type"].clone(),
            body["error"]["root_cause"][0]["type"].clone(),
        ));
    }

    let expected: Vec<(Value, Value)> = [
        "index_not_found_exception",
        "invalid_index_name_exception",
        "resource_already_exists_exception",
        "i_o_exception",
        "illegal_argument_exception",
        "parse_exception",
        "mapper_parsing_exception",
        "settings_exception",
    ]
    .into_iter()
    .map(|name| (Value::from(name), Value::from(name)))
    .collect();
    assert_eq!(types, expected);
}

/// T-53: OpenSearch wraps a refused mapping; `error.reason` carries the wrapper, `root_cause[0].reason` the original.
#[tokio::test]
async fn wrapped_error_keeps_its_root_cause() {
    let cause = "No handler for type [nope] declared on field [f]";
    let error = IndexError::mapper_parsing(cause).wrapped("Failed to parse mapping [_doc]: ");

    let (status, body) = rendered(error).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    assert_eq!(
        body["error"]["reason"],
        format!("Failed to parse mapping [_doc]: {cause}")
    );
    assert_eq!(body["error"]["root_cause"][0]["reason"], cause);
    assert_eq!(
        body["error"]["root_cause"][0]["type"],
        "mapper_parsing_exception"
    );
}
