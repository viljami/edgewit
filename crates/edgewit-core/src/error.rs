//! Errors core returns for index operations (ADR 0005); `edgewit` renders them as OpenSearch errors.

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
            Self::IoException => "i_o_exception",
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
    /// Whether OpenSearch reports `index` as a missing resource: `resource.type` `index_or_alias` and `resource.id`
    /// the index name (T-89).
    pub missing_resource: bool,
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
            missing_resource: false,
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
            missing_resource: false,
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
            missing_resource: false,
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
            missing_resource: true,
        }
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self::of_kind(ErrorKind::IoException, err.to_string())
    }
}
