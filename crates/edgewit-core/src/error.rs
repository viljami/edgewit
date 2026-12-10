//! Errors core returns for index operations (ADR 0005); `edgewit` renders them as OpenSearch errors.

/// The OpenSearch error type an [`IndexError`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    IndexNotFoundException,
    InvalidIndexNameException,
    ResourceAlreadyExistsException,
    /// The catalog could not be committed to disk; OpenSearch reports `java.io.IOException` as `i_o_exception`.
    IoException,
}

impl ErrorKind {
    /// The error type as OpenSearch spells it in `error.type`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::IndexNotFoundException => "index_not_found_exception",
            Self::InvalidIndexNameException => "invalid_index_name_exception",
            Self::ResourceAlreadyExistsException => "resource_already_exists_exception",
            Self::IoException => "i_o_exception",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndexError {
    pub kind: ErrorKind,
    pub reason: String,
    pub index: Option<String>,
}

impl IndexError {
    #[must_use]
    pub fn already_exists(name: &str) -> Self {
        Self {
            kind: ErrorKind::ResourceAlreadyExistsException,
            reason: format!("index [{name}] already exists"),
            index: Some(name.to_owned()),
        }
    }

    /// The error the catalog returns: OpenSearch names the existing index as `name/uuid`.
    #[must_use]
    pub fn already_exists_with_uuid(name: &str, uuid: &str) -> Self {
        Self {
            reason: format!("index [{name}/{uuid}] already exists"),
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
        }
    }

    #[must_use]
    pub fn not_found(name: &str) -> Self {
        Self {
            kind: ErrorKind::IndexNotFoundException,
            reason: format!("no such index [{name}]"),
            index: Some(name.to_owned()),
        }
    }
}

impl From<std::io::Error> for IndexError {
    fn from(err: std::io::Error) -> Self {
        Self {
            kind: ErrorKind::IoException,
            reason: err.to_string(),
            index: None,
        }
    }
}
