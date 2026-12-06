//! Errors core returns for index operations (ADR 0005); `edgewit` renders them as OpenSearch errors.

/// The OpenSearch error type an [`IndexError`] stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    IndexNotFoundException,
    ResourceAlreadyExistsException,
    /// The catalog could not be committed to disk; OpenSearch reports `java.io.IOException` as `io_exception`.
    IoException,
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
