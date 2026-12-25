//! Why a dictionary cannot be read.

use std::fmt;

/// What is wrong with a file of a dictionary.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Error(String);

impl Error {
    pub(crate) fn new(reason: impl Into<String>) -> Self {
        Self(reason.into())
    }

    /// `line` is not what it has to be.
    pub(crate) fn syntax(line: &str) -> Self {
        Self(format!("Invalid syntax: {line}"))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for Error {}
