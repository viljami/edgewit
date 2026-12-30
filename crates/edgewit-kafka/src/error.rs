//! Why a partition could not be read.

use std::fmt::{self, Display, Formatter};

use kafka_protocol::ResponseError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// The partition does not have the offset: its message is deleted, or did not come yet.
    OutOfRange,
    /// Anything else. The connection is of no more use.
    Failed(String),
}

impl Error {
    pub(crate) fn failed(why: impl Display) -> Self {
        Self::Failed(why.to_string())
    }

    /// The broker left out what it was asked for.
    pub(crate) fn unanswered() -> Self {
        Self::failed("the broker did not answer what it was asked")
    }

    /// Reads the `code` that an answer has.
    pub(crate) fn check(code: i16) -> Result<(), Self> {
        match ResponseError::try_from_code(code) {
            None => Ok(()),
            Some(ResponseError::OffsetOutOfRange) => Err(Self::OutOfRange),
            Some(refused) => Err(Self::failed(refused)),
        }
    }
}

impl Display for Error {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::OutOfRange => f.write_str("the partition does not have the offset"),
            Self::Failed(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for Error {}
