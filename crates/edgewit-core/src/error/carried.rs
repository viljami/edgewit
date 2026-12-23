//! An error of Edgewit's that goes through tantivy, as when a query fails on a document.

use std::{fmt, io, sync::Arc};

use tantivy::TantivyError;

use super::IndexError;

#[derive(Debug)]
struct Carried(IndexError);

impl fmt::Display for Carried {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0.reason)
    }
}

impl std::error::Error for Carried {}

impl From<IndexError> for TantivyError {
    fn from(error: IndexError) -> Self {
        Self::IoError(Arc::new(io::Error::other(Carried(error))))
    }
}

/// The error that `err` carries, as `io::Error::other` of a [`TantivyError`].
pub fn unpack(err: &io::Error) -> Option<IndexError> {
    let TantivyError::IoError(inner) = err.get_ref()?.downcast_ref()? else {
        return None;
    };
    let carried: &Carried = inner.get_ref()?.downcast_ref()?;
    Some(carried.0.clone())
}

#[cfg(test)]
mod tests;
