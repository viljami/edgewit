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

/// The one kind whose `reason` is null.
const NO_CLUSTER_MANAGER: &str = "cluster_manager_not_discovered_exception";

/// An error rendered as `{"error": {"root_cause": [{"type", "reason"}], "type", "reason"}, "status"}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenSearchError {
    status: StatusCode,
    kind: &'static str,
    reason: String,
    /// Rendered as `error.index` and `root_cause[0].index` when set.
    index: Option<String>,
    /// Rendered as `index_uuid` when set.
    index_uuid: Option<String>,
    /// Rendered as `resource.type` and `resource.id` (the index) when set: flat keys with a dot, as OpenSearch
    /// writes them.
    resource_type: Option<ResourceType>,
    /// Rendered as `"shard": "0"` when set.
    shard: bool,
    /// Where a parse error happened, what it wraps and its extra fields, boxed to keep the error small.
    detail: Option<Box<Detail>>,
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
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// A 500 `unsupported_operation_exception`: what OpenSearch answers a `_cat` API sorted by a column it does not have.
    #[must_use]
    pub fn unknown_sort_key(key: &str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            kind: "unsupported_operation_exception",
            ..Self::illegal_argument(format!("Unable to sort by unknown sort key `{key}`"))
        }
    }

    /// A 413 for a request body over `limits.max_body_bytes`. `limits` sends it without a body, as OpenSearch does.
    #[must_use]
    pub fn too_large() -> Self {
        Self {
            status: StatusCode::PAYLOAD_TOO_LARGE,
            kind: "content_too_long_exception",
            reason: "request body is larger than limits.max_body_bytes".to_owned(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// A 403 `security_exception`: what OpenSearch's security plugin answers a request its user may not make.
    #[must_use]
    pub fn security(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            kind: "security_exception",
            reason: reason.into(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// A 504 `timeout_exception`: what OpenSearch answers a wait that ran out of time.
    #[must_use]
    pub fn timeout(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::GATEWAY_TIMEOUT,
            kind: "timeout_exception",
            reason: reason.into(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// A 503 `cluster_manager_not_discovered_exception`: what OpenSearch answers a request for the cluster manager when
    /// none was elected in time. It gives no reason.
    #[must_use]
    pub fn no_cluster_manager() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            kind: NO_CLUSTER_MANAGER,
            reason: String::new(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// A 502 for a sidecar plugin that did not answer (ADR 0051). OpenSearch has no such answer: its plugins run inside
    /// the node.
    #[must_use]
    pub fn plugin_unavailable(reason: impl Into<String>) -> Self {
        Self {
            status: StatusCode::BAD_GATEWAY,
            kind: "plugin_unavailable_exception",
            reason: reason.into(),
            index: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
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
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }
}

impl OpenSearchError {
    /// The error this one wraps, if any.
    fn inner(&self) -> Option<&Self> {
        self.detail
            .as_ref()
            .and_then(|detail| detail.cause.as_ref())
    }

    /// Whether the error has only a `caused_by`: a search that failed on no shard.
    fn has_cause_alone(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|detail| detail.cause.is_none() && detail.caused_by.is_some())
    }

    /// The error as the cause of a failed search. OpenSearch shows Lucene's own errors as their own cause.
    fn caused(&self) -> Value {
        let mut shown = self.cause();
        if matches!(self.kind, "too_many_clauses" | "too_many_nested_clauses") {
            shown.insert("caused_by".into(), self.cause().into());
        }
        shown.into()
    }

    /// The error's own fields, as `error` (without `root_cause`) and each `_bulk` item error show them.
    #[must_use]
    pub(crate) fn cause(&self) -> Map<String, Value> {
        let mut cause = Map::new();
        cause.insert("type".into(), self.kind.into());
        let reason = match self.kind {
            NO_CLUSTER_MANAGER => Value::Null,
            _ => self.reason.as_str().into(),
        };
        cause.insert("reason".into(), reason);
        if let Some(index) = &self.index {
            if let Some(resource_type) = self.resource_type {
                cause.insert("resource.type".into(), resource_type.as_str().into());
                cause.insert("resource.id".into(), index.as_str().into());
            }
            if self.resource_type != Some(ResourceType::Aliases) {
                cause.insert("index".into(), index.as_str().into());
            }
        }
        if let Some(uuid) = &self.index_uuid {
            cause.insert("index_uuid".into(), uuid.as_str().into());
        }
        if self.shard {
            cause.insert("shard".into(), "0".into());
        }
        if let Some((line, col)) = self.detail.as_ref().and_then(|detail| detail.position) {
            cause.insert("line".into(), line.into());
            cause.insert("col".into(), col.into());
        }
        for (key, value) in self.detail.iter().flat_map(|detail| &detail.metadata) {
            let shown = match value.parse::<u64>() {
                // The limits a refused search passed: numbers in OpenSearch.
                Ok(number) if key.starts_with("bytes_") || *key == "max_buckets" => number.into(),
                _ => value.as_str().into(),
            };
            cause.insert((*key).into(), shown);
        }
        if let Some(caused_by) = self
            .detail
            .as_ref()
            .and_then(|detail| detail.caused_by.as_ref())
        {
            cause.insert("caused_by".into(), caused_by.cause().into());
        }
        if let Some(detail) = self
            .detail
            .as_ref()
            .filter(|detail| !detail.suppressed.is_empty())
        {
            let suppressed: Vec<Value> = detail
                .suppressed
                .iter()
                .map(|error| error.cause().into())
                .collect();
            cause.insert("suppressed".into(), suppressed.into());
        }
        if self.kind != "search_phase_execution_exception" {
            return cause;
        }
        if let Some(inner) = self.inner() {
            // OpenSearch groups identical shard failures: Edgewit reports the first shard's (ADR 0008).
            cause.remove("index");
            cause.insert("phase".into(), "query".into());
            cause.insert("grouped".into(), true.into());
            // A failure no shard owns, such as a scroll that expired, names shard -1 and no index or node.
            let shard = match &self.index {
                Some(index) => {
                    json!({"shard": 0, "index": index, "node": NODE_ID, "reason": inner.cause()})
                }
                None => json!({"shard": -1, "index": null, "reason": inner.cause()}),
            };
            cause.insert("failed_shards".into(), json!([shard]));
            cause.insert("caused_by".into(), inner.caused());
        } else if self.has_cause_alone() {
            // The shards answered, and putting their answers together failed.
            cause.insert("phase".into(), "fetch".into());
            cause.insert("grouped".into(), true.into());
            cause.insert("failed_shards".into(), json!([]));
        }
        cause
    }
}

/// The node id failed shards name: Edgewit is one node.
const NODE_ID: &str = "edgewit";

impl OpenSearchError {
    /// The error body OpenSearch answers: `error` (with `root_cause`) and `status`.
    #[must_use]
    pub fn body(self) -> Value {
        let cause = self.cause();
        let mut error = Map::new();
        if self.kind == "search_phase_execution_exception" && self.has_cause_alone() {
            error.insert("root_cause".into(), json!([]));
            error.extend(cause);
            return json!({ "error": error, "status": self.status.as_u16() });
        }
        let mut root_cause = match self.inner() {
            Some(inner) => inner.cause(),
            None => cause.clone(),
        };
        // As in OpenSearch: only the error itself names its cause.
        root_cause.remove("caused_by");
        root_cause.remove("suppressed");
        if let Some(reason) = self.detail.and_then(|detail| detail.root_cause) {
            root_cause.insert("reason".into(), reason.into());
        }
        error.insert("root_cause".into(), json!([root_cause]));
        error.extend(cause);
        json!({ "error": error, "status": self.status.as_u16() })
    }
}

impl IntoResponse for OpenSearchError {
    fn into_response(self) -> Response {
        let status = self.status;
        (status, render::json(&self.body(), false)).into_response()
    }
}

/// The rarely set parts of an [`OpenSearchError`].
#[derive(Debug, Clone, PartialEq, Eq)]
struct Detail {
    /// `root_cause[0].reason` when it differs from `reason`.
    root_cause: Option<String>,
    /// Rendered as `line` and `col` when set.
    position: Option<(usize, usize)>,
    /// The wrapped error: shown in full as the root cause, and for a search phase failure as the shard's reason.
    cause: Option<OpenSearchError>,
    /// Extra fields, such as an ingest processor's `processor_type`.
    metadata: Vec<(&'static str, String)>,
    /// Rendered as `caused_by`.
    caused_by: Option<OpenSearchError>,
    /// Rendered as `suppressed`.
    suppressed: Vec<OpenSearchError>,
}

/// Statuses follow OpenSearch (ADR 0005): `i_o_exception` is 500, as OpenSearch answers any exception it does not
/// classify, such as `java.io.IOException`. No `_` arm, so a new kind does not compile until it gets a status.
fn status(error: &IndexError) -> StatusCode {
    match error.kind {
        ErrorKind::IndexNotFoundException
        | ErrorKind::DocumentMissingException
        | ErrorKind::StatusException
        | ErrorKind::AliasesNotFoundException
        | ErrorKind::ResourceNotFoundException
        | ErrorKind::IndexTemplateMissingException
        | ErrorKind::RepositoryMissingException
        | ErrorKind::SnapshotMissingException
        | ErrorKind::SearchContextMissingException => StatusCode::NOT_FOUND,
        ErrorKind::RemoteStatusException(status) => {
            StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
        }
        ErrorKind::IoException
        | ErrorKind::ResponseException
        | ErrorKind::HttpHostConnectException
        | ErrorKind::UnknownHostException
        | ErrorKind::SocketTimeoutException
        | ErrorKind::SslException
        | ErrorKind::IllegalStateException
        | ErrorKind::ClassCastException
        | ErrorKind::NullPointerException
        | ErrorKind::InvalidShapeException
        | ErrorKind::UnsupportedOperationException
        | ErrorKind::TaskCancelledException
        | ErrorKind::AggregationExecutionException
        | ErrorKind::AggregationInitializationException
        | ErrorKind::RepositoryException
        | ErrorKind::RepositoryVerificationException
        | ErrorKind::SnapshotRestoreException
        | ErrorKind::SearchException
        | ErrorKind::FailProcessorException
        | ErrorKind::Exception
        | ErrorKind::MapperException
        | ErrorKind::PatternParse
        | ErrorKind::KeyParse
        | ErrorKind::FindMatch => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorKind::InvalidIndexNameException
        | ErrorKind::ResourceAlreadyExistsException
        | ErrorKind::IndexClosedException
        | ErrorKind::IllegalArgumentException
        | ErrorKind::ArithmeticException
        | ErrorKind::ScriptException
        | ErrorKind::RoutingMissingException
        | ErrorKind::RefusedStatusException
        | ErrorKind::RefusedException
        | ErrorKind::InvalidAliasNameException
        | ErrorKind::InvalidIndexTemplateException
        | ErrorKind::IndexManagementException
        | ErrorKind::MapperParsingException
        | ErrorKind::ParseException
        | ErrorKind::SettingsException
        | ErrorKind::StrictDynamicMappingException
        | ErrorKind::ActionRequestValidationException
        | ErrorKind::ValidationException
        | ErrorKind::XContentParseException
        | ErrorKind::NamedObjectNotFoundException
        | ErrorKind::JsonParseException
        | ErrorKind::ParsingException
        | ErrorKind::NumberFormatException
        | ErrorKind::DateTimeException
        | ErrorKind::ZoneRulesException
        | ErrorKind::ClassNotFoundException
        | ErrorKind::QueryShardException
        | ErrorKind::TooManyClauses
        | ErrorKind::TooManyNestedClauses
        | ErrorKind::InvalidSnapshotNameException => StatusCode::BAD_REQUEST,
        ErrorKind::VersionConflictEngineException | ErrorKind::SnapshotInUseDeletionException => {
            StatusCode::CONFLICT
        }
        ErrorKind::RejectedExecutionException | ErrorKind::CircuitBreakingException => {
            StatusCode::TOO_MANY_REQUESTS
        }
        ErrorKind::ChangesExpiredException => StatusCode::GONE,
        ErrorKind::SecurityException => StatusCode::FORBIDDEN,
        ErrorKind::SearchPhaseExecutionException => error
            .detail
            .as_ref()
            .and_then(|detail| detail.cause.clone().or_else(|| detail.caused_by.clone()))
            .map_or(StatusCode::BAD_REQUEST, |inner| {
                OpenSearchError::from(inner).status
            }),
        // A block's status is the first part of its description, as OpenSearch reports it.
        ErrorKind::ClusterBlockException if error.reason.contains("[FORBIDDEN/") => {
            StatusCode::FORBIDDEN
        }
        ErrorKind::ClusterBlockException if error.reason.contains("[TOO_MANY_REQUESTS/") => {
            StatusCode::TOO_MANY_REQUESTS
        }
        ErrorKind::ClusterBlockException
        | ErrorKind::UnavailableShardsException
        | ErrorKind::TooManyBucketsException => StatusCode::SERVICE_UNAVAILABLE,
    }
}

impl From<IndexError> for OpenSearchError {
    fn from(error: IndexError) -> Self {
        let status = status(&error);
        let position = error.position().map(|pos| (pos.line, pos.col));
        let metadata = error.metadata().to_vec();
        let (cause, caused_by, suppressed) =
            error.detail.map_or((None, None, Vec::new()), |detail| {
                (
                    detail.cause.map(Self::from),
                    detail.caused_by.map(Self::from),
                    detail.suppressed.into_iter().map(Self::from).collect(),
                )
            });
        Self {
            status,
            kind: error.kind.as_str(),
            reason: error.reason,
            index: error.index,
            index_uuid: error.index_uuid,
            resource_type: error.resource_type,
            shard: error.shard,
            detail: (position.is_some()
                || cause.is_some()
                || caused_by.is_some()
                || !suppressed.is_empty()
                || error.root_cause.is_some()
                || !metadata.is_empty())
            .then(|| {
                Box::new(Detail {
                    root_cause: error.root_cause,
                    position,
                    cause,
                    metadata,
                    caused_by,
                    suppressed,
                })
            }),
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
