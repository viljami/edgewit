//! `op_type` in a URL: whether an index request may replace a document.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use edgewit_core::{data_stream::Op, if_match::IfMatch};

use crate::{error::OpenSearchError, params};

pub(crate) const PARAM: &str = "op_type";

/// How an index request treats an existing document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Mode {
    /// `_doc`: create or replace.
    Index,
    /// `_create`: 409 when it exists.
    Create,
}

impl Mode {
    /// The mode of a request on `endpoint` (`_doc` or `_create`) with `query`. Without `op_type`, `_doc` replaces only
    /// a document the client names: one with a generated id is new.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for another `op_type`, or for `index` on `_create`.
    pub(super) fn parse(
        endpoint: Self,
        named: bool,
        query: &[(String, String)],
    ) -> Result<Self, OpenSearchError> {
        let refuse = |wanted: &str, found: &str| {
            Err(OpenSearchError::illegal_argument(format!(
                "opType must be {wanted}, found: [{found}]"
            )))
        };
        match (params::last(query, PARAM), endpoint) {
            (None, Self::Index) if !named => Ok(Self::Create),
            (None, endpoint) => Ok(endpoint),
            (Some(found), endpoint) => match (found.to_lowercase().as_str(), endpoint) {
                ("create", _) => Ok(Self::Create),
                ("index", Self::Index) => Ok(Self::Index),
                (_, Self::Create) => refuse("'create'", found),
                _ => refuse("'create' or 'index'", found),
            },
        }
    }

    /// What it is to a data stream.
    pub(super) fn op(self, condition: &IfMatch) -> Op {
        match self {
            Self::Index => Op::Index {
                conditional: condition.is_conditional(),
            },
            Self::Create => Op::Create,
        }
    }
}

#[cfg(test)]
mod tests;
