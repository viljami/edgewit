//! Why a component cannot be made. OpenSearch finds some mistakes when it reads a definition, and others only when an
//! analyzer first uses the component, which it reports under that analyzer's name.

use crate::error::IndexError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The definition is wrong, whoever uses it.
    Definition(IndexError),
    /// An analyzer with the component cannot be built.
    Use(IndexError),
    /// It has a filter of this name in it, and there is none; `why` says so for an index.
    Missing { name: String, why: String },
}

impl Refusal {
    /// OpenSearch's `illegal_argument_exception`, found on use.
    pub fn on_use(reason: impl Into<String>) -> Self {
        Self::Use(IndexError::illegal_argument(reason))
    }

    #[must_use]
    pub fn into_error(self) -> IndexError {
        match self {
            Self::Definition(error) | Self::Use(error) => error,
            Self::Missing { why, .. } => IndexError::illegal_argument(why),
        }
    }
}

impl From<IndexError> for Refusal {
    fn from(error: IndexError) -> Self {
        Self::Definition(error)
    }
}
