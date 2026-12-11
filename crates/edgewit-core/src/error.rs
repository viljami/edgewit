//! Errors core returns for index and document operations (ADR 0005, 0006); `edgewit` renders them as OpenSearch
//! errors.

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
    /// The catalog could not be committed to disk; OpenSearch reports `java.io.IOException` as `i_o_exception`.
    IoException,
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
}

impl ResourceType {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IndexOrAlias => "index_or_alias",
            Self::IndexExpression => "index_expression",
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

    /// The same error with `prefix` before its reason, keeping the original reason as the root cause.
    #[must_use]
    pub fn wrapped(self, prefix: &str) -> Self {
        Self {
            reason: format!("{prefix}{}", self.reason),
            root_cause: Some(self.root_cause.unwrap_or(self.reason)),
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

    /// Document APIs while recovery runs (spec §3 D3), with OpenSearch's reason before its state is recovered.
    #[must_use]
    pub fn recovering() -> Self {
        Self::of_kind(
            ErrorKind::ClusterBlockException,
            "blocked by: [SERVICE_UNAVAILABLE/1/state not recovered / initialized];",
        )
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::of_kind(ErrorKind::IoException, err.to_string())
    }
}
