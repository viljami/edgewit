//! T-86: how each `IndexError` kind renders as an OpenSearch error. OpenSearch answers an unclassified exception such
//! as `java.io.IOException` with 500 (`ExceptionsHelper.status`) and names it `i_o_exception`
//! (`OpenSearchException.getExceptionName`).

mod common;

use axum::{
    body::to_bytes,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use common::{AppServer, server};
use edgewit::error::OpenSearchError;
use edgewit_core::{
    error::{ErrorKind, IndexError},
    json_tree::Pos,
};
use rstest::rstest;
use serde_json::Value;

const AT: Pos = Pos { line: 1, col: 10 };

const BAD_NAME: &str = "must not start with '_'";
const UNKNOWN: &str = "unknown query [nope]";
const BAD_ALIAS: &str = ": must not start with '_', '-', or '+'";

fn strict_mapping() -> IndexError {
    IndexError::strict_dynamic_mapping("strict", "x", "_doc")
}

fn index_error(kind: ErrorKind) -> IndexError {
    let on_shard = IndexError::parsing(UNKNOWN, AT).on_shard("logs");
    match kind {
        ErrorKind::IllegalArgumentException => IndexError::illegal_argument("bad value"),
        ErrorKind::IndexNotFoundException => IndexError::not_found("logs"),
        ErrorKind::InvalidIndexNameException => IndexError::invalid_name("_logs", BAD_NAME),
        ErrorKind::ParseException => IndexError::parse("unknown key [foo] for create index"),
        ErrorKind::SettingsException => IndexError::settings("unknown setting [index.foo]"),
        ErrorKind::ResourceAlreadyExistsException => IndexError::already_exists("logs"),
        ErrorKind::MapperParsingException => IndexError::mapper_parsing("no handler for [nope]"),
        ErrorKind::MapperException => IndexError::of(kind, "analyzer [a] is not allowed"),
        ErrorKind::IoException => IndexError::from(std::io::Error::other("disk full")),
        ErrorKind::StrictDynamicMappingException => strict_mapping(),
        ErrorKind::VersionConflictEngineException => IndexError::document_exists("1", 1, "a", "b"),
        ErrorKind::DocumentMissingException => IndexError::document_missing("1", "logs", "uuid"),
        ErrorKind::RoutingMissingException => IndexError::routing_missing("logs", "1"),
        ErrorKind::ActionRequestValidationException => IndexError::validation("no script"),
        ErrorKind::ValidationException => IndexError::of(kind, "Validation Failed: 1: x;"),
        ErrorKind::ClusterBlockException => IndexError::recovering(),
        ErrorKind::UnavailableShardsException => IndexError::shard_unavailable("logs", 1),
        ErrorKind::StatusException
        | ErrorKind::RefusedStatusException
        | ErrorKind::MustacheException
        | ErrorKind::IndexOutOfBoundsException => IndexError::of(kind, "Rollup not found"),
        ErrorKind::ParsingException => IndexError::parsing(UNKNOWN, AT),
        ErrorKind::NumberFormatException => IndexError::number_format("abc"),
        ErrorKind::AggregationExecutionException
        | ErrorKind::AggregationInitializationException
        | ErrorKind::ScriptException
        | ErrorKind::ArithmeticException
        | ErrorKind::ArrayIndexOutOfBoundsException
        | ErrorKind::SyntaxException
        | ErrorKind::ClassCastException
        | ErrorKind::NullPointerException
        | ErrorKind::QueryShardException
        | ErrorKind::InputCoercionException
        | ErrorKind::DateTimeParseException => IndexError::of(kind, "failed to create query: x"),
        ErrorKind::InvalidAliasNameException => IndexError::invalid_alias("_a", BAD_ALIAS),
        ErrorKind::AliasesNotFoundException => IndexError::aliases_not_found("a"),
        ErrorKind::UnsupportedWeightedRoutingStateException
        | ErrorKind::PreferenceBasedSearchNotAllowedException
        | ErrorKind::DecommissioningFailedException
        | ErrorKind::IllegalStateException
        | ErrorKind::IngestionEngineException
        | ErrorKind::RuntimeException
        | ErrorKind::ResourceNotFoundException
        | ErrorKind::IndexTemplateMissingException
        | ErrorKind::InvalidIndexTemplateException
        | ErrorKind::QueryValidationException
        | ErrorKind::IndexManagementException
        | ErrorKind::IndexManagementForbidden => IndexError::of(kind, "a problem with [t]"),
        ErrorKind::SearchPhaseExecutionException => on_shard,
        ErrorKind::RepositoryException
        | ErrorKind::RepositoryVerificationException
        | ErrorKind::RepositoryMissingException
        | ErrorKind::SnapshotMissingException
        | ErrorKind::InvalidSnapshotNameException
        | ErrorKind::SnapshotRestoreException
        | ErrorKind::ConcurrentSnapshotExecutionException
        | ErrorKind::SnapshotInUseDeletionException => IndexError::of(kind, "[repo:snap] problem"),
        ErrorKind::TooManyBucketsException => IndexError::too_many_buckets(65_535, 65_536),
        ErrorKind::TooManyClauses => IndexError::too_many_clauses(1024),
        ErrorKind::TooManyNestedClauses => IndexError::too_many_nested_clauses(1024),
        ErrorKind::CircuitBreakingException => IndexError::of(kind, "[request] Data too large"),
        ErrorKind::TaskCancelledException => IndexError::of(kind, "The search was cancelled"),
        ErrorKind::SearchContextMissingException => IndexError::of(kind, "No search context [1]"),
        ErrorKind::IndexClosedException => IndexError::closed("logs", "uuid"),
        ErrorKind::FailProcessorException
        | ErrorKind::DocumentSourceMissingException
        | ErrorKind::Exception
        | ErrorKind::NoSuchFileException
        | ErrorKind::RefusedException
        | ErrorKind::Thrown(_)
        | ErrorKind::TooComplexToDeterminizeException
        | ErrorKind::PatternParse
        | ErrorKind::KeyParse
        | ErrorKind::InvalidShapeException
        | ErrorKind::UnsupportedOperationException
        | ErrorKind::FindMatch
        | ErrorKind::RemoteStatusException(_)
        | ErrorKind::ResponseException
        | ErrorKind::HttpHostConnectException
        | ErrorKind::UnknownHostException
        | ErrorKind::SocketTimeoutException
        | ErrorKind::SslException
        | ErrorKind::RejectedExecutionException
        | ErrorKind::SearchException
        | ErrorKind::NodeWeighedAwayException
        | ErrorKind::NodeDecommissionedException
        | ErrorKind::NamedObjectNotFoundException
        | ErrorKind::ClassNotFoundException
        | ErrorKind::DateTimeException
        | ErrorKind::ZoneRulesException
        | ErrorKind::XContentParseException
        | ErrorKind::NotXContentException
        | ErrorKind::UnexpectedEndOfInputException
        | ErrorKind::JsonParseException => IndexError::of(kind, "a reason"),
        ErrorKind::ChangesExpiredException => IndexError::changes_expired("logs", 0, 12),
        ErrorKind::SecurityException => IndexError::security("a sort on masked field [ssn]"),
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
#[case::named_object_not_found(ErrorKind::NamedObjectNotFoundException, StatusCode::BAD_REQUEST)]
#[case::decommissioning(ErrorKind::DecommissioningFailedException, StatusCode::BAD_REQUEST)]
#[case::class_not_found(ErrorKind::ClassNotFoundException, StatusCode::BAD_REQUEST)]
#[case::zone_offset(ErrorKind::DateTimeException, StatusCode::BAD_REQUEST)]
#[case::zone(ErrorKind::ZoneRulesException, StatusCode::BAD_REQUEST)]
#[case::parse(ErrorKind::ParseException, StatusCode::BAD_REQUEST)]
#[case::mapper_parsing(ErrorKind::MapperParsingException, StatusCode::BAD_REQUEST)]
#[case::mapper(ErrorKind::MapperException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::settings(ErrorKind::SettingsException, StatusCode::BAD_REQUEST)]
#[case::mustache(ErrorKind::MustacheException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::position(
    ErrorKind::IndexOutOfBoundsException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
#[case::io(ErrorKind::IoException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::no_file(ErrorKind::NoSuchFileException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::strict(ErrorKind::StrictDynamicMappingException, StatusCode::BAD_REQUEST)]
#[case::conflict(ErrorKind::VersionConflictEngineException, StatusCode::CONFLICT)]
#[case::missing_doc(ErrorKind::DocumentMissingException, StatusCode::NOT_FOUND)]
#[case::missing_source(ErrorKind::DocumentSourceMissingException, StatusCode::BAD_REQUEST)]
#[case::missing_routing(ErrorKind::RoutingMissingException, StatusCode::BAD_REQUEST)]
#[case::missing_rollup(ErrorKind::StatusException, StatusCode::NOT_FOUND)]
#[case::refused_status(ErrorKind::RefusedStatusException, StatusCode::BAD_REQUEST)]
#[case::validation(ErrorKind::ActionRequestValidationException, StatusCode::BAD_REQUEST)]
#[case::query_validation(ErrorKind::QueryValidationException, StatusCode::BAD_REQUEST)]
#[case::shard_limit(ErrorKind::ValidationException, StatusCode::BAD_REQUEST)]
#[case::x_content(ErrorKind::XContentParseException, StatusCode::BAD_REQUEST)]
#[case::json(ErrorKind::JsonParseException, StatusCode::BAD_REQUEST)]
#[case::no_json(ErrorKind::NotXContentException, StatusCode::BAD_REQUEST)]
#[case::cut_json(ErrorKind::UnexpectedEndOfInputException, StatusCode::BAD_REQUEST)]
#[case::recovering(ErrorKind::ClusterBlockException, StatusCode::SERVICE_UNAVAILABLE)]
#[case::unavailable_shard(ErrorKind::UnavailableShardsException, StatusCode::SERVICE_UNAVAILABLE)]
#[case::parsing(ErrorKind::ParsingException, StatusCode::BAD_REQUEST)]
#[case::query_shard(ErrorKind::QueryShardException, StatusCode::BAD_REQUEST)]
#[case::number_format(ErrorKind::NumberFormatException, StatusCode::BAD_REQUEST)]
#[case::input_coercion(ErrorKind::InputCoercionException, StatusCode::BAD_REQUEST)]
#[case::date_time(ErrorKind::DateTimeParseException, StatusCode::BAD_REQUEST)]
#[case::search_phase(ErrorKind::SearchPhaseExecutionException, StatusCode::BAD_REQUEST)]
#[case::invalid_alias(ErrorKind::InvalidAliasNameException, StatusCode::BAD_REQUEST)]
#[case::missing_alias(ErrorKind::AliasesNotFoundException, StatusCode::NOT_FOUND)]
#[case::missing_template(ErrorKind::ResourceNotFoundException, StatusCode::NOT_FOUND)]
#[case::template_missing(ErrorKind::IndexTemplateMissingException, StatusCode::NOT_FOUND)]
#[case::invalid_template(ErrorKind::InvalidIndexTemplateException, StatusCode::BAD_REQUEST)]
#[case::index_management(ErrorKind::IndexManagementException, StatusCode::BAD_REQUEST)]
#[case::of_another_team(ErrorKind::IndexManagementForbidden, StatusCode::FORBIDDEN)]
#[case::illegal_state(ErrorKind::IllegalStateException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::runtime(ErrorKind::RuntimeException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::repository(ErrorKind::RepositoryException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::repository_verification(
    ErrorKind::RepositoryVerificationException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
#[case::missing_repository(ErrorKind::RepositoryMissingException, StatusCode::NOT_FOUND)]
#[case::missing_snapshot(ErrorKind::SnapshotMissingException, StatusCode::NOT_FOUND)]
#[case::invalid_snapshot_name(ErrorKind::InvalidSnapshotNameException, StatusCode::BAD_REQUEST)]
#[case::concurrent_snapshot(ErrorKind::ConcurrentSnapshotExecutionException, StatusCode::CONFLICT)]
#[case::snapshot_restore(ErrorKind::SnapshotRestoreException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::snapshot_in_use(ErrorKind::SnapshotInUseDeletionException, StatusCode::CONFLICT)]
#[case::too_many_buckets(ErrorKind::TooManyBucketsException, StatusCode::SERVICE_UNAVAILABLE)]
#[case::too_many_clauses(ErrorKind::TooManyClauses, StatusCode::BAD_REQUEST)]
#[case::too_many_nested_clauses(ErrorKind::TooManyNestedClauses, StatusCode::BAD_REQUEST)]
#[case::circuit_breaking(ErrorKind::CircuitBreakingException, StatusCode::TOO_MANY_REQUESTS)]
#[case::cancelled(ErrorKind::TaskCancelledException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::context_missing(ErrorKind::SearchContextMissingException, StatusCode::NOT_FOUND)]
#[case::search(ErrorKind::SearchException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::weighed_away(ErrorKind::NodeWeighedAwayException, StatusCode::MISDIRECTED_REQUEST)]
#[case::decommissioned(ErrorKind::NodeDecommissionedException, StatusCode::FAILED_DEPENDENCY)]
#[case::closed(ErrorKind::IndexClosedException, StatusCode::BAD_REQUEST)]
#[case::fail_processor(ErrorKind::FailProcessorException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::too_complex(
    ErrorKind::TooComplexToDeterminizeException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
#[case::refused_exception(ErrorKind::RefusedException, StatusCode::BAD_REQUEST)]
#[case::exception(ErrorKind::Exception, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::pattern_parse(ErrorKind::PatternParse, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::key_parse(ErrorKind::KeyParse, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::find_match(ErrorKind::FindMatch, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::invalid_shape(ErrorKind::InvalidShapeException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::unsupported(
    ErrorKind::UnsupportedOperationException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
#[case::remote_status(ErrorKind::RemoteStatusException(401), StatusCode::UNAUTHORIZED)]
#[case::remote_refused(ErrorKind::HttpHostConnectException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::remote_unknown(ErrorKind::UnknownHostException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::remote_slow(ErrorKind::SocketTimeoutException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::remote_tls(ErrorKind::SslException, StatusCode::INTERNAL_SERVER_ERROR)]
#[case::rejected(ErrorKind::RejectedExecutionException, StatusCode::TOO_MANY_REQUESTS)]
#[case::changes_expired(ErrorKind::ChangesExpiredException, StatusCode::GONE)]
#[case::weights(
    ErrorKind::UnsupportedWeightedRoutingStateException,
    StatusCode::CONFLICT
)]
#[case::named_nodes(
    ErrorKind::PreferenceBasedSearchNotAllowedException,
    StatusCode::FORBIDDEN
)]
#[case::security(ErrorKind::SecurityException, StatusCode::FORBIDDEN)]
#[case::ingestion_engine(ErrorKind::IngestionEngineException, StatusCode::BAD_REQUEST)]
#[case::aggregation_execution(
    ErrorKind::AggregationExecutionException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
#[case::aggregation_initialization(
    ErrorKind::AggregationInitializationException,
    StatusCode::INTERNAL_SERVER_ERROR
)]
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
        ErrorKind::StrictDynamicMappingException,
        ErrorKind::VersionConflictEngineException,
        ErrorKind::DocumentMissingException,
        ErrorKind::DocumentSourceMissingException,
        ErrorKind::ActionRequestValidationException,
        ErrorKind::QueryValidationException,
        ErrorKind::ValidationException,
        ErrorKind::XContentParseException,
        ErrorKind::JsonParseException,
        ErrorKind::ClusterBlockException,
        ErrorKind::ParsingException,
        ErrorKind::QueryShardException,
        ErrorKind::AggregationExecutionException,
        ErrorKind::AggregationInitializationException,
        ErrorKind::NumberFormatException,
        ErrorKind::MustacheException,
        ErrorKind::IndexOutOfBoundsException,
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
        "strict_dynamic_mapping_exception",
        "version_conflict_engine_exception",
        "document_missing_exception",
        "document_source_missing_exception",
        "action_request_validation_exception",
        "query_validation_exception",
        "validation_exception",
        "x_content_parse_exception",
        "json_parse_exception",
        "cluster_block_exception",
        "parsing_exception",
        "query_shard_exception",
        "aggregation_execution_exception",
        "aggregation_initialization_exception",
        "number_format_exception",
        "mustache_exception",
        "index_out_of_bounds_exception",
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

/// A document error names the index, its uuid and the shard, as OpenSearch does for `version_conflict_engine_exception`.
#[tokio::test]
async fn document_errors_name_index_uuid_and_shard() {
    let (_, body) = rendered(IndexError::document_missing("1", "logs", "abc")).await;
    for cause in [&body["error"], &body["error"]["root_cause"][0]] {
        assert_eq!(cause["index"], "logs");
        assert_eq!(cause["index_uuid"], "abc");
        assert_eq!(cause["shard"], "0");
    }
}

/// Document APIs report a missing index as an `index_expression`, index APIs as an `index_or_alias`.
#[tokio::test]
async fn missing_index_resource_type_depends_on_the_api() {
    let (_, index_api) = rendered(IndexError::not_found("logs")).await;
    let (_, document_api) = rendered(IndexError::not_found("logs").for_documents()).await;
    assert_eq!(index_api["error"]["resource.type"], "index_or_alias");
    assert_eq!(document_api["error"]["resource.type"], "index_expression");
    assert_eq!(document_api["error"]["resource.id"], "logs");
}

/// A parse error names its line and column, in `error` and in `root_cause[0]`.
#[tokio::test]
async fn parse_errors_name_line_and_col() {
    let (_, body) = rendered(IndexError::parsing("unknown query [nope]", AT)).await;
    for cause in [&body["error"], &body["error"]["root_cause"][0]] {
        assert_eq!(cause["line"], 1);
        assert_eq!(cause["col"], 10);
    }
}

/// A shard failure wraps its cause: the root cause is the shard's error, and `failed_shards` names the shard.
#[tokio::test]
async fn search_phase_failure_groups_its_shard_failure() {
    let (status, body) =
        rendered(IndexError::parsing("unknown query [nope]", AT).on_shard("logs")).await;

    assert_eq!(status, StatusCode::BAD_REQUEST);
    let error = &body["error"];
    assert_eq!(error["type"], "search_phase_execution_exception");
    assert_eq!(error["reason"], "all shards failed");
    assert_eq!(error["phase"], "query");
    assert_eq!(error["grouped"], true);
    assert!(error.get("index").is_none());
    assert_eq!(error["root_cause"][0]["type"], "parsing_exception");
    let shard = &error["failed_shards"][0];
    assert_eq!(shard["index"], "logs");
    assert_eq!(shard["node"], "edgewit");
    assert_eq!(shard["reason"]["reason"], "unknown query [nope]");
    assert_eq!(shard["reason"]["line"], 1);
}

/// The keys of `error` (without `root_cause`) and of `root_cause[0]`.
fn error_keys(body: &Value) -> [Vec<String>; 2] {
    let keys = |value: &Value| {
        let mut keys: Vec<String> = value
            .as_object()
            .expect("object")
            .keys()
            .filter(|key| *key != "root_cause")
            .cloned()
            .collect();
        keys.sort();
        keys
    };
    [keys(&body["error"]), keys(&body["error"]["root_cause"][0])]
}

/// T-89: OpenSearch's extra fields, as flat keys with a dot, in `error` and `root_cause[0]`.
#[rstest]
#[case::not_found(
    IndexError::not_found("logs"),
    &["index", "index_uuid", "reason", "resource.id", "resource.type", "type"][..]
)]
#[case::already_exists(
    IndexError::already_exists_with_uuid("logs", "abc"),
    &["index", "index_uuid", "reason", "type"][..]
)]
#[case::no_index(IndexError::illegal_argument("bad value"), &["reason", "type"][..])]
#[tokio::test]
async fn index_errors_carry_opensearch_fields(#[case] error: IndexError, #[case] keys: &[&str]) {
    let (_, body) = rendered(error).await;

    assert_eq!(error_keys(&body), [keys, keys]);
    let cause = &body["error"]["root_cause"][0];
    if keys.contains(&"resource.id") {
        assert_eq!(cause["index_uuid"], "_na_");
        assert_eq!(cause["resource.type"], "index_or_alias");
        assert_eq!(cause["resource.id"], "logs");
    } else if keys.contains(&"index_uuid") {
        assert_eq!(cause["index_uuid"], "abc");
    }
}

/// T-89 AC3: an unknown route's error has no index fields.
#[rstest]
#[tokio::test]
async fn unknown_route_error_has_no_index_fields(server: AppServer) {
    let response = server.get("/_no_such_route/x/y").await;

    response.assert_status(StatusCode::BAD_REQUEST);
    let body: Value = response.json();
    assert_eq!(body["error"]["type"], "illegal_argument_exception");
    assert_eq!(error_keys(&body), [["reason", "type"], ["reason", "type"]]);
}
