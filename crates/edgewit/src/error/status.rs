//! The HTTP status of each kind of error.

use axum::http::StatusCode;
use edgewit_core::error::{ErrorKind, IndexError};

use super::OpenSearchError;

/// Statuses follow OpenSearch (ADR 0005): `i_o_exception` is 500, as OpenSearch answers any exception it does not
/// classify, such as `java.io.IOException`. No `_` arm, so a new kind does not compile until it gets a status.
pub(super) fn of(error: &IndexError) -> StatusCode {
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
        ErrorKind::RemoteStatusException(status) => of_remote(status),
        ErrorKind::IoException
        | ErrorKind::NoSuchFileException
        | ErrorKind::ResponseException
        | ErrorKind::HttpHostConnectException
        | ErrorKind::UnknownHostException
        | ErrorKind::SocketTimeoutException
        | ErrorKind::SslException
        | ErrorKind::IllegalStateException
        | ErrorKind::RuntimeException
        | ErrorKind::ClassCastException
        | ErrorKind::MustacheException
        | ErrorKind::IndexOutOfBoundsException
        | ErrorKind::ArrayIndexOutOfBoundsException
        | ErrorKind::SyntaxException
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
        | ErrorKind::TooComplexToDeterminizeException
        | ErrorKind::Exception
        | ErrorKind::ArithmeticException
        | ErrorKind::MapperException
        | ErrorKind::PatternParse
        | ErrorKind::KeyParse
        | ErrorKind::FindMatch
        | ErrorKind::Thrown(_) => StatusCode::INTERNAL_SERVER_ERROR,
        ErrorKind::InvalidIndexNameException
        | ErrorKind::ResourceAlreadyExistsException
        | ErrorKind::IndexClosedException
        | ErrorKind::IngestionEngineException
        | ErrorKind::IllegalArgumentException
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
        | ErrorKind::QueryValidationException
        | ErrorKind::ValidationException
        | ErrorKind::XContentParseException
        | ErrorKind::NamedObjectNotFoundException
        | ErrorKind::JsonParseException
        | ErrorKind::NotXContentException
        | ErrorKind::UnexpectedEndOfInputException
        | ErrorKind::ParsingException
        | ErrorKind::NumberFormatException
        | ErrorKind::DateTimeException
        | ErrorKind::ZoneRulesException
        | ErrorKind::InputCoercionException
        | ErrorKind::DateTimeParseException
        | ErrorKind::ClassNotFoundException
        | ErrorKind::DecommissioningFailedException
        | ErrorKind::QueryShardException
        | ErrorKind::TooManyClauses
        | ErrorKind::TooManyNestedClauses
        | ErrorKind::InvalidSnapshotNameException
        | ErrorKind::DocumentSourceMissingException => StatusCode::BAD_REQUEST,
        ErrorKind::VersionConflictEngineException
        | ErrorKind::SnapshotInUseDeletionException
        | ErrorKind::ConcurrentSnapshotExecutionException
        | ErrorKind::UnsupportedWeightedRoutingStateException => StatusCode::CONFLICT,
        ErrorKind::RejectedExecutionException | ErrorKind::CircuitBreakingException => {
            StatusCode::TOO_MANY_REQUESTS
        }
        ErrorKind::ChangesExpiredException => StatusCode::GONE,
        ErrorKind::SecurityException
        | ErrorKind::IndexManagementForbidden
        | ErrorKind::PreferenceBasedSearchNotAllowedException => StatusCode::FORBIDDEN,
        ErrorKind::SearchPhaseExecutionException => of_search(error),
        ErrorKind::NodeWeighedAwayException => StatusCode::MISDIRECTED_REQUEST,
        ErrorKind::NodeDecommissionedException => StatusCode::FAILED_DEPENDENCY,
        ErrorKind::ClusterBlockException => of_block(&error.reason),
        ErrorKind::UnavailableShardsException | ErrorKind::TooManyBucketsException => {
            StatusCode::SERVICE_UNAVAILABLE
        }
    }
}

fn of_remote(status: u16) -> StatusCode {
    StatusCode::from_u16(status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR)
}

/// The status of a block, the first part of its description, as OpenSearch reports it.
fn of_block(reason: &str) -> StatusCode {
    if reason.contains("[FORBIDDEN/") {
        StatusCode::FORBIDDEN
    } else if reason.contains("[TOO_MANY_REQUESTS/") {
        StatusCode::TOO_MANY_REQUESTS
    } else {
        StatusCode::SERVICE_UNAVAILABLE
    }
}

/// The status of a failed search: that of its cause.
fn of_search(error: &IndexError) -> StatusCode {
    let cause = error.detail.as_ref();
    let cause = cause.and_then(|detail| detail.cause.clone().or_else(|| detail.caused_by.clone()));
    cause.map_or(StatusCode::BAD_REQUEST, |cause| {
        OpenSearchError::from(cause).status
    })
}
