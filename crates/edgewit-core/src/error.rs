//! Errors core returns for index and document operations (ADR 0005, 0006); `edgewit` renders them as OpenSearch
//! errors.

use crate::json_tree::Pos;

/// The OpenSearch error type an [`IndexError`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    IllegalArgumentException,
    IndexNotFoundException,
    InvalidIndexNameException,
    MapperParsingException,
    ParseException,
    ResourceAlreadyExistsException,
    SettingsException,
    StrictDynamicMappingException,
    VersionConflictEngineException,
    DocumentMissingException,
    ActionRequestValidationException,
    XContentParseException,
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
    /// A missing rollup job, as the index-management plugin reports it (404, ADR 0013).
    StatusException,
    /// The catalog could not be committed to disk; OpenSearch reports `java.io.IOException` as `i_o_exception`.
    IoException,
    /// An alias name OpenSearch refuses (400).
    InvalidAliasNameException,
    /// An alias that a remove or a delete names does not exist (404).
    AliasesNotFoundException,
    /// A request that would leave the cluster in a state OpenSearch forbids, such as two write indices for one
    /// alias (500, as OpenSearch answers it).
    IllegalStateException,
    /// A missing index template on `GET` (404).
    ResourceNotFoundException,
    /// A missing index template on `DELETE` (404).
    IndexTemplateMissingException,
    /// A template body OpenSearch refuses as invalid (400).
    InvalidIndexTemplateException,
    /// An ISM policy the index-management plugin refuses beyond parsing, such as a clashing `ism_template` (400).
    IndexManagementException,
    /// A shard whose node is not live, in a cluster (503, ADR 0022).
    UnavailableShardsException,
    /// A snapshot repository that cannot be registered or used (500).
    RepositoryException,
    /// A snapshot repository that is not registered (404).
    RepositoryMissingException,
    /// A snapshot that does not exist (404).
    SnapshotMissingException,
    /// A snapshot name OpenSearch refuses, such as one already taken (400).
    InvalidSnapshotNameException,
    /// A restore that would overwrite an open index (500).
    SnapshotRestoreException,
    /// An aggregation would create more than `search.max_buckets` buckets (OpenSearch's 65535).
    TooManyBucketsException,
}

impl ErrorKind {
    /// The error type as OpenSearch spells it in `error.type`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IllegalArgumentException => "illegal_argument_exception",
            Self::IndexNotFoundException => "index_not_found_exception",
            Self::InvalidIndexNameException => "invalid_index_name_exception",
            Self::MapperParsingException => "mapper_parsing_exception",
            Self::ParseException => "parse_exception",
            Self::ResourceAlreadyExistsException => "resource_already_exists_exception",
            Self::SettingsException => "settings_exception",
            Self::StrictDynamicMappingException => "strict_dynamic_mapping_exception",
            Self::VersionConflictEngineException => "version_conflict_engine_exception",
            Self::DocumentMissingException => "document_missing_exception",
            Self::ActionRequestValidationException => "action_request_validation_exception",
            Self::XContentParseException => "x_content_parse_exception",
            Self::JsonParseException => "json_parse_exception",
            Self::ClusterBlockException => "cluster_block_exception",
            Self::IoException => "i_o_exception",
            Self::StatusException => "status_exception",
            Self::NumberFormatException => "number_format_exception",
            Self::ParsingException => "parsing_exception",
            Self::QueryShardException => "query_shard_exception",
            Self::SearchPhaseExecutionException => "search_phase_execution_exception",
            Self::AggregationExecutionException => "aggregation_execution_exception",
            Self::AggregationInitializationException => "aggregation_initialization_exception",
            Self::InvalidAliasNameException => "invalid_alias_name_exception",
            Self::AliasesNotFoundException => "aliases_not_found_exception",
            Self::IllegalStateException => "illegal_state_exception",
            Self::ResourceNotFoundException => "resource_not_found_exception",
            Self::IndexTemplateMissingException => "index_template_missing_exception",
            Self::InvalidIndexTemplateException => "invalid_index_template_exception",
            Self::IndexManagementException => "index_management_exception",
            Self::UnavailableShardsException => "unavailable_shards_exception",
            Self::RepositoryException => "repository_exception",
            Self::RepositoryMissingException => "repository_missing_exception",
            Self::SnapshotMissingException => "snapshot_missing_exception",
            Self::InvalidSnapshotNameException => "invalid_snapshot_name_exception",
            Self::SnapshotRestoreException => "snapshot_restore_exception",
            Self::TooManyBucketsException => "too_many_buckets_exception",
        }
    }
}

/// OpenSearch's `resource.type` for a missing index.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ResourceType {
    /// Index APIs.
    IndexOrAlias,
    /// Document APIs.
    IndexExpression,
    /// Missing aliases: `resource.id` lists them, and there is no `index`.
    Aliases,
}

impl ResourceType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IndexOrAlias => "index_or_alias",
            Self::IndexExpression => "index_expression",
            Self::Aliases => "aliases",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexError {
    pub kind: ErrorKind,
    pub reason: String,
    pub index: Option<String>,
    /// `root_cause[0].reason` when it differs from `reason`: OpenSearch wraps some errors, such as a refused mapping,
    /// in a message of its own and reports the original only as the root cause.
    pub root_cause: Option<String>,
    /// OpenSearch's `index_uuid`: the existing index's uuid, or `_na_` when there is none (T-89).
    pub index_uuid: Option<String>,
    /// OpenSearch's `resource.type` for a missing index, with `resource.id` the index name (T-89): `index_or_alias`
    /// for index APIs, `index_expression` for document APIs.
    pub resource_type: Option<ResourceType>,
    /// Whether OpenSearch names the shard (`"shard": "0"`), as it does for errors of one document.
    pub shard: bool,
    /// Search errors' position and cause, boxed to keep the error small.
    pub detail: Option<Box<Detail>>,
}

/// What a search request's errors add (ADR 0008).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Detail {
    /// Where in the request body a parse error is (`line`, `col`), as OpenSearch reports it.
    pub position: Option<Pos>,
    /// The error this one wraps, shown in full as the root cause: a search's shard failure, or the parse error under
    /// an `x_content_parse_exception`.
    pub cause: Option<IndexError>,
}

impl IndexError {
    /// An error OpenSearch reports without an index name, such as a refused create body (T-52).
    fn of_kind(kind: ErrorKind, reason: impl Into<String>) -> Self {
        Self {
            kind,
            reason: reason.into(),
            index: None,
            root_cause: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    #[must_use]
    pub fn illegal_argument(reason: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::IllegalArgumentException, reason)
    }

    #[must_use]
    pub fn mapper_parsing(reason: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::MapperParsingException, reason)
    }

    /// The same error with `prefix` before its reason, as a mapping parse error. A mapping error keeps its own reason
    /// as the root cause; an illegal argument is a plain Java exception to OpenSearch, so the wrapper becomes the root.
    #[must_use]
    pub fn wrapped(self, prefix: &str) -> Self {
        let reason = format!("{prefix}{}", self.reason);
        if self.kind == ErrorKind::IllegalArgumentException {
            return Self::mapper_parsing(reason);
        }
        Self {
            root_cause: Some(self.root_cause.unwrap_or(self.reason)),
            reason,
            ..self
        }
    }

    #[must_use]
    pub fn parse(reason: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::ParseException, reason)
    }

    #[must_use]
    pub fn settings(reason: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::SettingsException, reason)
    }

    #[must_use]
    pub fn already_exists(name: &str) -> Self {
        Self {
            kind: ErrorKind::ResourceAlreadyExistsException,
            reason: format!("index [{name}] already exists"),
            index: Some(name.to_owned()),
            root_cause: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// The error the catalog returns: OpenSearch names the existing index as `name/uuid`.
    #[must_use]
    pub fn already_exists_with_uuid(name: &str, uuid: &str) -> Self {
        Self {
            reason: format!("index [{name}/{uuid}] already exists"),
            index_uuid: Some(uuid.to_owned()),
            ..Self::already_exists(name)
        }
    }

    /// OpenSearch's error for a name it refuses, such as `_all` inside a comma list (T-98).
    #[must_use]
    pub fn invalid_name(name: &str, why: &str) -> Self {
        Self {
            kind: ErrorKind::InvalidIndexNameException,
            reason: format!("Invalid index name [{name}], {why}."),
            index: Some(name.to_owned()),
            root_cause: None,
            index_uuid: None,
            resource_type: None,
            shard: false,
            detail: None,
        }
    }

    /// OpenSearch's error for a name `PUT /{index}` refuses (T-58): its reason has no closing period.
    #[must_use]
    pub fn invalid_new_name(name: &str, why: &str) -> Self {
        Self {
            reason: format!("Invalid index name [{name}], {why}"),
            ..Self::invalid_name(name, why)
        }
    }

    #[must_use]
    pub fn not_found(name: &str) -> Self {
        Self {
            kind: ErrorKind::IndexNotFoundException,
            reason: format!("no such index [{name}]"),
            index: Some(name.to_owned()),
            root_cause: None,
            index_uuid: Some("_na_".to_owned()),
            resource_type: Some(ResourceType::IndexOrAlias),
            shard: false,
            detail: None,
        }
    }

    /// The same missing-index error as document APIs report it.
    #[must_use]
    pub fn for_documents(self) -> Self {
        Self {
            resource_type: self.resource_type.map(|_| ResourceType::IndexExpression),
            ..self
        }
    }

    /// An error about document `id` in `index` (`index_uuid`): OpenSearch names the index, its uuid and the shard.
    fn of_document(kind: ErrorKind, reason: String, index: &str, index_uuid: &str) -> Self {
        Self {
            index: Some(index.to_owned()),
            index_uuid: Some(index_uuid.to_owned()),
            shard: true,
            ..Self::of_kind(kind, reason)
        }
    }

    /// `_create` of an id that exists.
    #[must_use]
    pub fn document_exists(id: &str, version: u64, index: &str, index_uuid: &str) -> Self {
        Self::of_document(
            ErrorKind::VersionConflictEngineException,
            format!(
                "[{id}]: version conflict, document already exists (current version [{version}])"
            ),
            index,
            index_uuid,
        )
    }

    /// `_update` of a missing document without an upsert.
    #[must_use]
    pub fn document_missing(id: &str, index: &str, index_uuid: &str) -> Self {
        Self::of_document(
            ErrorKind::DocumentMissingException,
            format!("[{id}]: document missing"),
            index,
            index_uuid,
        )
    }

    #[must_use]
    pub fn strict_dynamic_mapping(field: &str, parent: &str) -> Self {
        Self::of_kind(
            ErrorKind::StrictDynamicMappingException,
            format!(
                "mapping set to strict, dynamic introduction of [{field}] within [{parent}] is not allowed"
            ),
        )
    }

    /// OpenSearch's `ActionRequestValidationException` with one failure: `Validation Failed: 1: <failure>;`.
    #[must_use]
    pub fn validation(failure: &str) -> Self {
        Self::of_kind(
            ErrorKind::ActionRequestValidationException,
            format!("Validation Failed: 1: {failure};"),
        )
    }

    #[must_use]
    pub fn of(kind: ErrorKind, reason: impl Into<String>) -> Self {
        Self::of_kind(kind, reason)
    }

    /// Java's `NumberFormatException` for `text`, which OpenSearch reports as it is.
    #[must_use]
    pub fn number_format(text: &str) -> Self {
        Self::of_kind(
            ErrorKind::NumberFormatException,
            format!("For input string: \"{text}\""),
        )
    }

    /// OpenSearch's `parsing_exception` at `pos` of the request body.
    #[must_use]
    pub fn parsing(reason: impl Into<String>, pos: Pos) -> Self {
        Self {
            detail: Some(Box::new(Detail {
                position: Some(pos),
                cause: None,
            })),
            ..Self::of_kind(ErrorKind::ParsingException, reason)
        }
    }

    /// OpenSearch's `x_content_parse_exception` `[line:col] [<parser>] <what>` at `pos`, with `cause` as its root
    /// cause when it wraps one.
    #[must_use]
    pub fn x_content(pos: Pos, parser: &str, what: &str, cause: Option<Self>) -> Self {
        Self {
            detail: cause.map(|cause| {
                Box::new(Detail {
                    position: None,
                    cause: Some(cause),
                })
            }),
            ..Self::of_kind(
                ErrorKind::XContentParseException,
                format!("[{}:{}] [{parser}] {what}", pos.line, pos.col),
            )
        }
    }

    /// OpenSearch's `too_many_buckets_exception`: an aggregation would create more than `max` buckets.
    #[must_use]
    pub fn too_many_buckets(max: usize, count: usize) -> Self {
        Self::of_kind(
            ErrorKind::TooManyBucketsException,
            format!(
                "Trying to create too many buckets. Must be less than or equal to: [{max}] but was [{count}]. This limit \
                 can be set by changing the [search.max_buckets] cluster level setting."
            ),
        )
    }

    /// A search failure on the shard of `index`: OpenSearch's `search_phase_execution_exception` "all shards failed"
    /// with this error as the shard's reason (ADR 0008).
    #[must_use]
    pub fn on_shard(self, index: &str) -> Self {
        Self {
            index: Some(index.to_owned()),
            detail: Some(Box::new(Detail {
                position: None,
                cause: Some(self),
            })),
            ..Self::of_kind(
                ErrorKind::SearchPhaseExecutionException,
                "all shards failed",
            )
        }
    }

    /// Where in the request body this error is, if it says.
    #[must_use]
    pub fn position(&self) -> Option<Pos> {
        self.detail.as_ref().and_then(|detail| detail.position)
    }

    /// OpenSearch's `unavailable_shards_exception`: shard `number` of `index` has no live node (ADR 0022).
    #[must_use]
    pub fn shard_unavailable(index: &str, number: u32) -> Self {
        Self {
            index: Some(index.to_owned()),
            ..Self::of_kind(
                ErrorKind::UnavailableShardsException,
                format!("[{index}][{number}] primary shard is not active"),
            )
        }
    }

    /// Document APIs while recovery runs (spec §3 D3), with OpenSearch's reason before its state is recovered.
    #[must_use]
    pub fn recovering() -> Self {
        Self::of_kind(
            ErrorKind::ClusterBlockException,
            "blocked by: [SERVICE_UNAVAILABLE/1/state not recovered / initialized];",
        )
    }
}

impl IndexError {
    /// OpenSearch's `invalid_alias_name_exception` for `name`, saying `why`.
    #[must_use]
    pub fn invalid_alias(name: &str, why: &str) -> Self {
        Self::of_kind(
            ErrorKind::InvalidAliasNameException,
            format!("Invalid alias name [{name}]{why}"),
        )
    }

    /// OpenSearch's 404 `aliases_not_found_exception` for `names` (a comma list).
    #[must_use]
    pub fn aliases_not_found(names: &str) -> Self {
        Self {
            index: Some(names.to_owned()),
            resource_type: Some(ResourceType::Aliases),
            ..Self::of_kind(
                ErrorKind::AliasesNotFoundException,
                format!("aliases [{names}] missing"),
            )
        }
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::of_kind(ErrorKind::IoException, err.to_string())
    }
}
