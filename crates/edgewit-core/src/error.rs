//! Errors core returns for index and document operations (ADR 0005, 0006); `edgewit` renders them as OpenSearch
//! errors.

use crate::json_tree::Pos;

pub use java::{is_of_opensearch, java_name};
pub use kind::ErrorKind;
pub use resource::ResourceType;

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
    /// Where the reader was when a plain error came up, which only a parser around it shows.
    pub reader: Option<Pos>,
    /// The error this one wraps, shown in full as the root cause: a search's shard failure, or the parse error under
    /// an `x_content_parse_exception`.
    pub cause: Option<IndexError>,
    /// Extra fields OpenSearch adds to the error, such as an ingest processor's `processor_type`.
    pub metadata: Vec<(&'static str, String)>,
    /// The error this one was caused by, which OpenSearch shows as `caused_by`.
    pub caused_by: Option<IndexError>,
    /// The errors this one stands for, which OpenSearch shows as `suppressed`.
    pub suppressed: Vec<IndexError>,
    /// Whether it comes from a document that a query names, and not from the query: OpenSearch reads the document once
    /// the whole request is parsed, so that no parser wraps the error.
    pub is_of_read: bool,
}

impl IndexError {
    /// An error OpenSearch reports without an index name, such as a refused create body (T-52).
    pub(crate) fn of_kind(kind: ErrorKind, reason: impl Into<String>) -> Self {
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

    /// A 403 `security_exception`: what the security plugin answers a request its user may not make.
    #[must_use]
    pub fn security(reason: impl Into<String>) -> Self {
        Self::of_kind(ErrorKind::SecurityException, reason)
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
        let is_plain = matches!(
            self.kind,
            ErrorKind::IllegalArgumentException
                | ErrorKind::IllegalStateException
                | ErrorKind::NullPointerException
                | ErrorKind::NumberFormatException
                | ErrorKind::ValidationException
        );
        let mut error = Self::mapper_parsing(reason);
        if self.kind == ErrorKind::ParseException {
            return error.with_caused_by(self.clone()).rooted_in(self);
        }
        if !is_plain {
            error.kind = self.kind;
            error.root_cause = Some(
                self.root_cause
                    .clone()
                    .unwrap_or_else(|| self.reason.clone()),
            );
        }
        error.with_caused_by(self)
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

    /// A read or write of the closed index `name`.
    #[must_use]
    pub fn closed(name: &str, uuid: &str) -> Self {
        Self {
            kind: ErrorKind::IndexClosedException,
            reason: "closed".to_owned(),
            index: Some(name.to_owned()),
            root_cause: None,
            index_uuid: Some(uuid.to_owned()),
            resource_type: None,
            shard: false,
            detail: None,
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
    pub(crate) fn of_document(
        kind: ErrorKind,
        reason: String,
        index: &str,
        index_uuid: &str,
    ) -> Self {
        Self {
            index: Some(index.to_owned()),
            index_uuid: Some(index_uuid.to_owned()),
            shard: true,
            ..Self::of_kind(kind, reason)
        }
    }

    /// OpenSearch's refusal of a new field under `dynamic` `mode` (`strict` or `strict_allow_templates`).
    #[must_use]
    pub fn strict_dynamic_mapping(mode: &str, field: &str, parent: &str) -> Self {
        Self::of_kind(
            ErrorKind::StrictDynamicMappingException,
            format!(
                "mapping set to {mode}, dynamic introduction of [{field}] within [{parent}] is not allowed"
            ),
        )
    }

    /// OpenSearch's `ActionRequestValidationException` with one failure: `Validation Failed: 1: <failure>;`.
    #[must_use]
    pub fn validation(failure: &str) -> Self {
        Self::validations(&[failure.to_owned()])
    }

    /// [`IndexError::validation`] with every failure found, numbered from 1.
    #[must_use]
    pub fn validations(failures: &[String]) -> Self {
        Self::of_kind(
            ErrorKind::ActionRequestValidationException,
            numbered(failures),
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
                ..Detail::default()
            })),
            ..Self::of_kind(ErrorKind::ParsingException, reason)
        }
    }

    /// OpenSearch's `x_content_parse_exception` `[line:col] [<parser>] <what>` at `pos`, with the `cause` it
    /// wraps, if any, as its root cause.
    #[must_use]
    pub fn x_content(pos: Pos, parser: &str, what: &str, cause: Option<Self>) -> Self {
        let error = Self::of_kind(
            ErrorKind::XContentParseException,
            format!("[{}:{}] [{parser}] {what}", pos.line, pos.col),
        );
        match cause {
            Some(cause) if cause.is_of_read() => cause,
            // A plain Java exception to OpenSearch, which does not look into it for the root cause.
            Some(cause) if cause.kind.is_plain() => error.with_caused_by(cause),
            cause => Self {
                detail: cause.map(|cause| {
                    // The innermost parser that failed is the root cause.
                    let inner = cause
                        .detail
                        .as_ref()
                        .and_then(|detail| detail.cause.clone());
                    Box::new(Detail {
                        cause: Some(inner.unwrap_or_else(|| cause.clone())),
                        caused_by: Some(cause),
                        ..Detail::default()
                    })
                }),
                ..error
            },
        }
    }

    /// This error, as one that reading a document gave.
    #[must_use]
    pub fn of_read(mut self) -> Self {
        self.detail.get_or_insert_with(Box::default).is_of_read = true;
        self
    }

    /// Whether reading a document gave it, which a query names.
    #[must_use]
    pub fn is_of_read(&self) -> bool {
        let detail = self.detail.as_ref();
        detail.is_some_and(|detail| detail.is_of_read)
    }

    /// A search failure that no shard owns, such as a scroll that expired: `search_phase_execution_exception` "all
    /// shards failed" with this error as the reason of shard -1.
    #[must_use]
    pub fn on_no_shard(self) -> Self {
        Self {
            detail: Some(Box::new(Detail {
                cause: Some(self),
                ..Detail::default()
            })),
            ..Self::of_kind(
                ErrorKind::SearchPhaseExecutionException,
                "all shards failed",
            )
        }
    }

    /// A search failure on the shard of `index`: OpenSearch's `search_phase_execution_exception` "all shards failed"
    /// with this error as the shard's reason (ADR 0008).
    #[must_use]
    pub fn on_shard(self, index: &str) -> Self {
        Self {
            index: Some(index.to_owned()),
            detail: Some(Box::new(Detail {
                cause: Some(self),
                ..Detail::default()
            })),
            ..Self::of_kind(
                ErrorKind::SearchPhaseExecutionException,
                "all shards failed",
            )
        }
    }

    /// The error with the extra field `key`, as OpenSearch adds `processor_type` to an ingest error.
    #[must_use]
    pub fn with_metadata(mut self, key: &'static str, value: impl Into<String>) -> Self {
        let detail = self.detail.get_or_insert_with(Box::default);
        detail.metadata.retain(|(existing, _)| *existing != key);
        detail.metadata.push((key, value.into()));
        self
    }

    /// This error, caused by `cause`, which OpenSearch shows as `caused_by`.
    #[must_use]
    pub fn with_caused_by(mut self, cause: Self) -> Self {
        self.detail.get_or_insert_with(Box::default).caused_by = Some(cause);
        self
    }

    /// This error, which stands for `errors`: OpenSearch shows them as `suppressed`.
    #[must_use]
    pub fn suppressing(mut self, errors: Vec<Self>) -> Self {
        if !errors.is_empty() {
            self.detail.get_or_insert_with(Box::default).suppressed = errors;
        }
        self
    }

    /// This error, caused by `cause`, which OpenSearch also shows as the root cause.
    #[must_use]
    pub fn rooted_in(mut self, cause: Self) -> Self {
        self.detail.get_or_insert_with(Box::default).cause = Some(cause.clone());
        self.with_caused_by(cause)
    }

    /// The extra fields OpenSearch adds to this error.
    #[must_use]
    pub fn metadata(&self) -> &[(&'static str, String)] {
        self.detail.as_ref().map_or(&[], |detail| &detail.metadata)
    }

    /// The error, which came up when the reader was at `pos`.
    #[must_use]
    pub fn read_at(mut self, pos: Pos) -> Self {
        self.detail.get_or_insert_with(Box::default).reader = Some(pos);
        self
    }

    /// Where in the request body this error is, if it says.
    #[must_use]
    pub fn position(&self) -> Option<Pos> {
        self.detail.as_ref().and_then(|detail| detail.position)
    }

    /// Where in the request body this error or the one that caused it is, if either says.
    #[must_use]
    pub fn place(&self) -> Option<Pos> {
        let detail = self.detail.as_ref()?;
        let cause = detail.caused_by.as_ref();
        detail
            .position
            .or(detail.reader)
            .or_else(|| cause?.place())
    }

    /// OpenSearch's `unavailable_shards_exception`: shard `number` of `index` has no live node (ADR 0022).
    #[must_use]
    pub fn shard_unavailable(index: &str, number: u32) -> Self {
        Self::of_kind(
            ErrorKind::UnavailableShardsException,
            format!("[{index}][{number}] primary shard is not active"),
        )
    }

    /// OpenSearch's `cluster_block_exception` (403) for a write to the follower index `index` (ADR 0087).
    #[must_use]
    pub fn replication_blocked(index: &str) -> Self {
        Self::of_kind(
            ErrorKind::ClusterBlockException,
            format!(
                "index [{index}] blocked by: [FORBIDDEN/1000/index read-only(cross-cluster-replication)];"
            ),
        )
    }

    /// A change feed read of shard `number` of `index` that needs deletes before `oldest`, the oldest one the shard
    /// still keeps (ADR 0074).
    #[must_use]
    pub fn changes_expired(index: &str, number: u32, oldest: u64) -> Self {
        Self {
            index: Some(index.to_owned()),
            ..Self::of_kind(
                ErrorKind::ChangesExpiredException,
                format!(
                    "shard [{number}] of [{index}] keeps deletes from _seq_no [{oldest}] on, and this position needs older ones; read the index again from since=0"
                ),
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
        carried::unpack(&err)
            .unwrap_or_else(|| Self::of_kind(ErrorKind::IoException, err.to_string()))
    }
}

/// Every failure of a validation, numbered from 1: `Validation Failed: 1: <failure>;2: <failure>;`.
#[must_use]
pub fn numbered(failures: &[String]) -> String {
    let each = failures.iter().zip(1..);
    let listed: Vec<String> = each.map(|(why, n)| format!("{n}: {why};")).collect();
    format!("Validation Failed: {}", listed.concat())
}

mod carried;
mod document;
mod java;
mod kind;
mod resource;
mod search;
#[cfg(test)]
pub mod told;
