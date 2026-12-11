//! OpenSearch's structured error shape (spec §5, ADR 0002) and the unknown-route and wrong-method fallbacks.
//!
//! Real OpenSearch answers unknown routes and wrong methods with a plain string. Edgewit uses the structured shape
//! with OpenSearch's wording in `reason` (documented divergence, spec §1).

use axum::{
    http::{Method, StatusCode, Uri, header::ALLOW},
    response::{IntoResponse, Response},
};
use edgewit_core::error::{ErrorKind, IndexError, ResourceType};
use serde_json::{Map, Value, json};

use crate::render;

/// An error rendered as `{"error": {"root_cause": [{"type", "reason"}], "type", "reason"}, "status"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSearchError {
    status: StatusCode,
    kind: &'static str,
    reason: String,
    /// Rendered as `error.index` and `root_cause[0].index` when set.
    index: Option<String>,
    /// `root_cause[0].reason` when it differs from `reason`.
    root_cause: Option<String>,
    /// Rendered as `index_uuid` when set.
    index_uuid: Option<String>,
    /// Rendered as `resource.type` and `resource.id` (the index) when set: flat keys with a dot, as OpenSearch
    /// writes them.
    resource_type: Option<ResourceType>,
    /// Rendered as `"shard": "0"` when set.
    shard: bool,
}

impl OpenSearchError {
    /// The HTTP status this error is sent with; HEAD answers use it without the body.
    #[must_use]
    pub fn status(&self) -> StatusCode {
        self.status
    }

    /// A 400 `illegal_argument_exception`.
    #[must_use]
    pub fn illegal_argument(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            kind: "illegal_argument_exception",
            reason: reason.into(),
            index: None,
            root_cause: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
        }
    }

    /// A 405 `method_not_allowed_exception`. The caller adds the `Allow` header.
    #[must_use]
    pub fn method_not_allowed(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::METHOD_NOT_ALLOWED,
            kind: "method_not_allowed_exception",
            reason: reason.into(),
            index: None,
            root_cause: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
        }
    }
}

impl OpenSearchError {
    /// The error's own fields, as `error` (without `root_cause`) and each `_bulk` item error show them.
    #[must_use]
    pub(crate) fn cause(&self) -> Map<String, Value> {
        let mut cause = Map::new();
        cause.insert("type".into(), self.kind.into());
        cause.insert("reason".into(), self.reason.as_str().into());
        if let Some(index) = &self.index {
            if let Some(resource_type) = self.resource_type {
                cause.insert("resource.type".into(), resource_type.as_str().into());
                cause.insert("resource.id".into(), index.as_str().into());
            }
            cause.insert("index".into(), index.as_str().into());
        }
        if let Some(uuid) = &self.index_uuid {
            cause.insert("index_uuid".into(), uuid.as_str().into());
        }
        if self.shard {
            cause.insert("shard".into(), "0".into());
        }
        cause
    }
}

impl IntoResponse for OpenSearchError {
    fn into_response(self) -> Response {
        let cause = self.cause();
        let mut error = Map::new();
        let mut root_cause = cause.clone();
        if let Some(reason) = self.root_cause {
            root_cause.insert("reason".into(), reason.into());
        }
        error.insert("root_cause".into(), json!([root_cause]));
        error.extend(cause);
        let body = json!({ "error": error, "status": self.status.as_u16() });
        (self.status, render::json(&body, false)).into_response()
    }
}

/// Statuses follow OpenSearch (ADR 0005): `i_o_exception` is 500, as OpenSearch answers any exception it does not
/// classify, such as `java.io.IOException`. No `_` arm, so a new kind does not compile until it gets a status.
impl From<IndexError> for OpenSearchError {
    fn from(error: IndexError) -> Self {
        let status = match error.kind {
            ErrorKind::IndexNotFoundException | ErrorKind::DocumentMissingException => {
                StatusCode::NOT_FOUND
            }
            ErrorKind::IoException => StatusCode::INTERNAL_SERVER_ERROR,
            ErrorKind::InvalidIndexNameException | ErrorKind::ResourceAlreadyExistsException => {
                StatusCode::BAD_REQUEST
            }
            ErrorKind::IllegalArgumentException
            | ErrorKind::MapperParsingException
            | ErrorKind::ParseException
            | ErrorKind::SettingsException
            | ErrorKind::StrictDynamicMappingException
            | ErrorKind::ActionRequestValidationException
            | ErrorKind::XContentParseException
            | ErrorKind::JsonParseException => StatusCode::BAD_REQUEST,
            ErrorKind::VersionConflictEngineException => StatusCode::CONFLICT,
            ErrorKind::ClusterBlockException => StatusCode::SERVICE_UNAVAILABLE,
        };
        Self {
            status,
            kind: error.kind.as_str(),
            reason: error.reason,
            index: error.index,
            root_cause: error.root_cause,
            index_uuid: error.index_uuid,
            resource_type: error.resource_type,
            shard: error.shard,
        }
    }
}

/// Lets handlers returning `Result<_, Response>` use `?` on an `OpenSearchError`.
impl From<OpenSearchError> for Response {
    fn from(error: OpenSearchError) -> Self {
        error.into_response()
    }
}

/// The request URI as OpenSearch echoes it: path and query string, as received.
fn path_and_query(uri: &Uri) -> &str {
    uri.path_and_query()
        .map_or("/", |path_and_query| path_and_query.as_str())
}

/// `Router::fallback`: no route matches the path.
pub async fn no_handler(method: Method, uri: Uri) -> OpenSearchError {
    no_handler_sync(&method, &uri)
}

pub fn no_handler_sync(method: &Method, uri: &Uri) -> OpenSearchError {
    if let &Method::HEAD = method {
        OpenSearchError::illegal_argument("")
    } else {
        OpenSearchError::illegal_argument(format!(
            "no handler found for uri [{}] and method [{method}]",
            path_and_query(uri)
        ))
    }
}

/// The 405 for a route that only accepts `allowed`, with an `Allow` header. Both list the methods sorted.
pub fn method_not_allowed(allowed: &[Method], method: &Method, uri: &Uri) -> Response {
    let mut names: Vec<&str> = allowed.iter().map(Method::as_str).collect();
    names.sort_unstable();
    let list = names.join(", ");
    let error = OpenSearchError::method_not_allowed(format!(
        "Incorrect HTTP method for uri [{}] and method [{method}], allowed: [{list}]",
        path_and_query(uri)
    ));
    ([(ALLOW, list)], error).into_response()
}
