//! The OpenSearch error types core errors stand for.

/// The OpenSearch error type an [`IndexError`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    IllegalArgumentException,
    IndexNotFoundException,
    InvalidIndexNameException,
    MapperParsingException,
    /// An analyzer where a mapping cannot have it (500).
    MapperException,
    ParseException,
    ResourceAlreadyExistsException,
    SettingsException,
    StrictDynamicMappingException,
    VersionConflictEngineException,
    DocumentMissingException,
    DocumentSourceMissingException,
    /// A write or read of an index whose `_routing` is required, without a `routing` (400, ADR 0097).
    RoutingMissingException,
    ActionRequestValidationException,
    /// Parts of a query that do not go together, or places that are not on the map (ADR 0284).
    QueryValidationException,
    /// Edgewit's or OpenSearch's own check of a change, such as the shard limit (ADR 0133).
    ValidationException,
    XContentParseException,
    NamedObjectNotFoundException,
    JsonParseException,
    /// Document APIs before recovery ends (spec §3 D3).
    ClusterBlockException,
    /// A query that does not parse, with its position.
    ParsingException,
    /// A query that parses but does not fit the mapping.
    QueryShardException,
    /// A search whose shards failed; its `cause` is the shard failure (ADR 0008).
    SearchPhaseExecutionException,
    /// An aggregation that cannot run on a shard, such as an order on a missing aggregation (500, ADR 0009).
    AggregationExecutionException,
    /// An aggregation that cannot be built, such as a metric with nested aggregations (500, ADR 0009).
    AggregationInitializationException,
    /// A number parameter given as a string that is not one: Java's `NumberFormatException`.
    NumberFormatException,
    /// Java's `DateTimeException`, such as for a time zone's offset that is too large.
    DateTimeException,
    /// And its `ZoneRulesException` for a time zone that there is not.
    ZoneRulesException,
    /// A script that fails, with why as its cause (400).
    ScriptException,
    /// A mustache template that fails while it is written (500).
    MustacheException,
    /// Java errors as the cause of another one.
    IndexOutOfBoundsException,
    ArrayIndexOutOfBoundsException,
    /// Lucene's error for the syntax of a `query_string`.
    SyntaxException,
    ArithmeticException,
    ClassCastException,
    NullPointerException,
    /// A shape on the map that cannot be, as the cause of another error.
    InvalidShapeException,
    UnsupportedOperationException,
    /// A class that OpenSearch looks for by a name in a request, as the cause of another error.
    ClassNotFoundException,
    /// A missing rollup job, as the index-management plugin reports it (404, ADR 0013).
    StatusException,
    /// OpenSearch's `status_exception` for a request it refuses, 400.
    RefusedStatusException,
    /// [`ErrorKind::Exception`] for a request OpenSearch refuses, 400.
    RefusedException,
    /// OpenSearch's `status_exception` with the status another cluster answered (a remote reindex).
    RemoteStatusException(u16),
    /// What another cluster answered instead of a success, as the cause of the one above.
    ResponseException,
    /// Another cluster that cannot be reached (500): refused, unknown, too slow or without TLS.
    HttpHostConnectException,
    UnknownHostException,
    SocketTimeoutException,
    SslException,
    /// The catalog could not be committed to disk; OpenSearch reports `java.io.IOException` as `i_o_exception`.
    IoException,
    /// A file or directory that is not there, as the cause of another error (500).
    NoSuchFileException,
    /// An alias name OpenSearch refuses (400).
    InvalidAliasNameException,
    /// An alias that a remove or a delete names does not exist (404).
    AliasesNotFoundException,
    /// A request that would leave the cluster in a state OpenSearch forbids, such as two write indices for one
    /// alias (500, as OpenSearch answers it).
    IllegalStateException,
    /// A missing index template on `GET` (404).
    ResourceNotFoundException,
    /// A change of the weights of the zones that another change went before (409).
    UnsupportedWeightedRoutingStateException,
    /// A zone that cannot be taken out of service (400).
    DecommissioningFailedException,
    /// A search that names nodes while the zones have weights (403).
    PreferenceBasedSearchNotAllowedException,
    /// A missing index template on `DELETE` (404).
    IndexTemplateMissingException,
    /// A template body OpenSearch refuses as invalid (400).
    InvalidIndexTemplateException,
    /// An ISM policy the index-management plugin refuses beyond parsing, such as a clashing `ism_template` (400).
    IndexManagementException,
    /// [`ErrorKind::IndexManagementException`] for what belongs to another team (403).
    IndexManagementForbidden,
    /// A shard whose node is not live, in a cluster (503, ADR 0022).
    UnavailableShardsException,
    /// A snapshot repository that cannot be registered or used (500).
    RepositoryException,
    /// A snapshot repository that a node cannot write to and read back (500).
    RepositoryVerificationException,
    /// A snapshot repository that is not registered (404).
    RepositoryMissingException,
    /// A snapshot that does not exist (404).
    SnapshotMissingException,
    /// A snapshot name OpenSearch refuses, such as one already taken (400).
    InvalidSnapshotNameException,
    /// A restore that would overwrite an open index (500).
    SnapshotRestoreException,
    ConcurrentSnapshotExecutionException,
    /// The deletion of a snapshot that an index is searched from (409).
    SnapshotInUseDeletionException,
    /// An aggregation would create more than `search.max_buckets` buckets (OpenSearch's 65535).
    TooManyBucketsException,
    /// A `bool` with more clauses than `indices.query.bool.max_clause_count` (400).
    TooManyClauses,
    /// A query whose `bool`s together hold too many clauses (400).
    TooManyNestedClauses,
    /// A search that would keep more memory than the node's `indices.breaker.request.limit` (429).
    CircuitBreakingException,
    /// A search nobody waits for any more (500, ADR 0115).
    TaskCancelledException,
    /// A scroll or point in time that expired or was never opened (404).
    SearchContextMissingException,
    /// A search a context refuses, such as `search_after` in a scroll (500).
    SearchException,
    /// A search of this node goes to no shard here: its weight is 0 (ADR 0211).
    NodeWeighedAwayException,
    /// This node was taken out of the cluster by its attribute.
    NodeDecommissionedException,
    /// Too many open scrolls or points in time (429).
    RejectedExecutionException,
    /// A write to an index that reads its documents from a stream (400).
    IngestionEngineException,
    /// A read or write of a closed index (400).
    IndexClosedException,
    /// An ingest pipeline's `fail` processor (500).
    FailProcessorException,
    /// A Java exception OpenSearch wraps without a type of its own, such as a `dissect` pattern it cannot parse (500).
    Exception,
    /// A `dissect` pattern that does not parse, under an [`ErrorKind::Exception`].
    PatternParse,
    /// A `dissect` key that does not parse, under an [`ErrorKind::Exception`].
    KeyParse,
    /// A `dissect` pattern that does not match its field (500).
    FindMatch,
    /// A change feed position whose deletes the shard no longer keeps (410, ADR 0074).
    ChangesExpiredException,
    /// What the security plugin refuses a user (403), such as a search on a masked field (ADR 0040).
    SecurityException,
    /// A document that is no JSON object, under a [`ErrorKind::MapperParsingException`].
    NotXContentException,
    /// A document that ends too soon, under a [`ErrorKind::MapperParsingException`].
    UnexpectedEndOfInputException,
    /// What OpenSearch's JSON parser says of a value of another type, under a [`ErrorKind::MapperParsingException`].
    InputCoercionException,
    /// A date in none of a field's formats, under an [`ErrorKind::IllegalArgumentException`].
    DateTimeParseException,
    /// A Java `RuntimeException`, such as for a `span_multi` of more words than a query may have clauses (500).
    RuntimeException,
    /// A text with too many ways through it for `concatenate_graph` (500).
    TooComplexToDeterminizeException,
    /// Any other Java exception that a script throws (500).
    Thrown(super::Thrown),
}

const WEIGHTED_ROUTING_STATE: &str = "unsupported_weighted_routing_state_exception";

impl ErrorKind {
    /// Whether it is a plain Java exception to OpenSearch's parsers, which is no root cause of what wraps it.
    #[must_use]
    pub const fn is_plain(self) -> bool {
        matches!(
            self,
            Self::IllegalArgumentException
                | Self::NumberFormatException
                | Self::DateTimeException
                | Self::ZoneRulesException
                | Self::NullPointerException
                | Self::IllegalStateException
                | Self::InputCoercionException
                | Self::RuntimeException
        )
    }

    /// The error type as OpenSearch spells it in `error.type`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IllegalArgumentException => "illegal_argument_exception",
            Self::IndexNotFoundException => "index_not_found_exception",
            Self::InvalidIndexNameException => "invalid_index_name_exception",
            Self::MapperParsingException => "mapper_parsing_exception",
            Self::MapperException => "mapper_exception",
            Self::ParseException | Self::SyntaxException => "parse_exception",
            Self::ResourceAlreadyExistsException => "resource_already_exists_exception",
            Self::SettingsException => "settings_exception",
            Self::StrictDynamicMappingException => "strict_dynamic_mapping_exception",
            Self::VersionConflictEngineException => "version_conflict_engine_exception",
            Self::DocumentMissingException => "document_missing_exception",
            Self::DocumentSourceMissingException => "document_source_missing_exception",
            Self::RoutingMissingException => "routing_missing_exception",
            Self::ActionRequestValidationException => "action_request_validation_exception",
            Self::QueryValidationException => "query_validation_exception",
            Self::ValidationException => "validation_exception",
            Self::XContentParseException => "x_content_parse_exception",
            Self::NamedObjectNotFoundException => "named_object_not_found_exception",
            Self::JsonParseException => "json_parse_exception",
            Self::NotXContentException => "not_x_content_exception",
            Self::UnexpectedEndOfInputException => "unexpected_end_of_input_exception",
            Self::ClusterBlockException => "cluster_block_exception",
            Self::IoException => "i_o_exception",
            Self::NoSuchFileException => "no_such_file_exception",
            Self::StatusException
            | Self::RefusedStatusException
            | Self::RemoteStatusException(_) => "status_exception",
            Self::ResponseException => "response_exception",
            Self::HttpHostConnectException => "http_host_connect_exception",
            Self::UnknownHostException => "unknown_host_exception",
            Self::SocketTimeoutException => "socket_timeout_exception",
            Self::SslException => "s_s_l_exception",
            Self::NumberFormatException => "number_format_exception",
            Self::DateTimeException => "date_time_exception",
            Self::ZoneRulesException => "zone_rules_exception",
            Self::ClassNotFoundException => "class_not_found_exception",
            Self::ParsingException => "parsing_exception",
            Self::QueryShardException => "query_shard_exception",
            Self::ScriptException => "script_exception",
            Self::MustacheException => "mustache_exception",
            Self::IndexOutOfBoundsException => "index_out_of_bounds_exception",
            Self::ArrayIndexOutOfBoundsException => "array_index_out_of_bounds_exception",
            Self::ArithmeticException => "arithmetic_exception",
            Self::TooComplexToDeterminizeException => "too_complex_to_determinize_exception",
            Self::ClassCastException => "class_cast_exception",
            Self::NullPointerException => "null_pointer_exception",
            Self::InvalidShapeException => "invalid_shape_exception",
            Self::UnsupportedOperationException => "unsupported_operation_exception",
            Self::SearchPhaseExecutionException => "search_phase_execution_exception",
            Self::AggregationExecutionException => "aggregation_execution_exception",
            Self::AggregationInitializationException => "aggregation_initialization_exception",
            Self::InvalidAliasNameException => "invalid_alias_name_exception",
            Self::AliasesNotFoundException => "aliases_not_found_exception",
            Self::IllegalStateException => "illegal_state_exception",
            Self::RuntimeException => "runtime_exception",
            Self::UnsupportedWeightedRoutingStateException => WEIGHTED_ROUTING_STATE,
            Self::DecommissioningFailedException => "decommissioning_failed_exception",
            Self::PreferenceBasedSearchNotAllowedException => {
                "preference_based_search_not_allowed_exception"
            }
            Self::ResourceNotFoundException => "resource_not_found_exception",
            Self::IndexTemplateMissingException => "index_template_missing_exception",
            Self::InvalidIndexTemplateException => "invalid_index_template_exception",
            Self::IndexManagementException | Self::IndexManagementForbidden => {
                "index_management_exception"
            }
            Self::UnavailableShardsException => "unavailable_shards_exception",
            Self::RepositoryException => "repository_exception",
            Self::RepositoryVerificationException => "repository_verification_exception",
            Self::RepositoryMissingException => "repository_missing_exception",
            Self::SnapshotMissingException => "snapshot_missing_exception",
            Self::InvalidSnapshotNameException => "invalid_snapshot_name_exception",
            Self::SnapshotRestoreException => "snapshot_restore_exception",
            Self::ConcurrentSnapshotExecutionException => "concurrent_snapshot_execution_exception",
            Self::SnapshotInUseDeletionException => "snapshot_in_use_deletion_exception",
            Self::TooManyBucketsException => "too_many_buckets_exception",
            Self::TaskCancelledException => "task_cancelled_exception",
            Self::TooManyClauses => "too_many_clauses",
            Self::TooManyNestedClauses => "too_many_nested_clauses",
            Self::CircuitBreakingException => "circuit_breaking_exception",
            Self::SearchContextMissingException => "search_context_missing_exception",
            Self::SearchException => "search_exception",
            Self::NodeWeighedAwayException => "node_weighed_away_exception",
            Self::NodeDecommissionedException => "node_decommissioned_exception",
            Self::RejectedExecutionException => "rejected_execution_exception",
            Self::IngestionEngineException => "ingestion_engine_exception",
            Self::IndexClosedException => "index_closed_exception",
            Self::FailProcessorException => "fail_processor_exception",
            Self::Exception | Self::RefusedException => "exception",
            Self::PatternParse => "pattern_parse",
            Self::KeyParse => "key_parse",
            Self::FindMatch => "find_match",
            Self::ChangesExpiredException => "changes_expired_exception",
            Self::SecurityException => "security_exception",
            Self::InputCoercionException => "input_coercion_exception",
            Self::DateTimeParseException => "date_time_parse_exception",
            Self::Thrown(class) => class.name(),
        }
    }
}
