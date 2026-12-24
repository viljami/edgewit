//! Optimistic concurrency (ADR 0105): a write that says which version of the document it was made from, by the
//! `_seq_no` and `_primary_term` a read returned, and is refused when the document has changed since.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use serde_json::Value;

use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
    java_number,
    shard::Decide,
    store::StoredDoc,
};

/// OpenSearch's `UNASSIGNED_SEQ_NO`, which its clients may send for "no condition".
const UNASSIGNED: i64 = -2;

/// A write's `if_seq_no` and `if_primary_term`, as given: either may be missing until [`IfMatch::failure`] is asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IfMatch {
    seq_no: Option<u64>,
    /// 0 when not given, as in OpenSearch.
    primary_term: u64,
}

impl IfMatch {
    /// The condition that the document is still the one with `seq_no` and `primary_term`.
    #[must_use]
    pub fn of(seq_no: u64, primary_term: u64) -> Self {
        Self {
            seq_no: Some(seq_no),
            primary_term,
        }
    }

    /// Takes `if_seq_no`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a negative one other than -2.
    pub fn set_seq_no(&mut self, seq_no: i64) -> Result<(), IndexError> {
        self.seq_no = match u64::try_from(seq_no) {
            Ok(seq_no) => Some(seq_no),
            Err(_) if seq_no == UNASSIGNED => None,
            Err(_) => {
                return Err(IndexError::illegal_argument(format!(
                    "sequence numbers must be non negative. got [{seq_no}]."
                )));
            }
        };
        Ok(())
    }

    /// Takes `if_primary_term`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a negative one.
    pub fn set_primary_term(&mut self, term: i64) -> Result<(), IndexError> {
        self.primary_term = u64::try_from(term).map_err(|_| {
            IndexError::illegal_argument(format!("primary term must be non negative. got [{term}]"))
        })?;
        Ok(())
    }

    /// Whether the write is conditional.
    #[must_use]
    pub fn is_conditional(self) -> bool {
        self.seq_no.is_some()
    }

    /// What OpenSearch's validation says when only one of the two is given.
    #[must_use]
    pub fn failure(self) -> Option<String> {
        match (self.seq_no, self.primary_term) {
            (None, 0) => None,
            (None, term) => Some(format!(
                "ifSeqNo is unassigned, but primary term is [{term}]"
            )),
            (Some(_), 0) => Some("ifSeqNo is set, but primary term is [0]".to_owned()),
            (Some(_), _) => None,
        }
    }

    /// Checks the condition of an index (`create` false), create or delete request.
    ///
    /// # Errors
    ///
    /// OpenSearch's `action_request_validation_exception` for half a condition, and for any on a create.
    pub fn validate(self, create: bool) -> Result<(), IndexError> {
        if create && self != Self::default() {
            return Err(IndexError::validation(
                "create operations do not support compare and set. use index instead",
            ));
        }
        self.failure()
            .map_or(Ok(()), |failure| Err(IndexError::validation(&failure)))
    }

    /// `decide`, refusing its change to document `id` of `meta` when the document is not the one this condition
    /// names while its shard's primary term is `term`. What `decide` itself refuses comes first, as in OpenSearch.
    #[must_use]
    pub fn guard<'a>(
        self,
        meta: &IndexMeta,
        id: &str,
        term: u64,
        decide: Decide<'a>,
    ) -> Decide<'a> {
        let Some(seq_no) = self.seq_no else {
            return decide;
        };
        let (index, uuid, id) = (meta.name.clone(), meta.uuid.clone(), id.to_owned());
        Box::new(move |current| {
            let change = decide(current)?;
            if current.is_some_and(|doc| doc.seq_no == seq_no) && self.primary_term == term {
                return Ok(change);
            }
            let reason = format!(
                "[{id}]: version conflict, required seqNo [{seq_no}], primary term [{}]. {}",
                self.primary_term,
                found(current, term)
            );
            Err(IndexError::of_document(
                ErrorKind::VersionConflictEngineException,
                reason,
                &index,
                &uuid,
            ))
        })
    }
}

fn found(current: Option<&StoredDoc>, term: u64) -> String {
    current.map_or_else(
        || "but no document was found".to_owned(),
        |doc| {
            format!(
                "current document has seqNo [{}] and primary term [{term}]",
                doc.seq_no
            )
        },
    )
}

/// A JSON number, or a number as text, as the `long` OpenSearch reads it as: a fraction is cut off.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` for anything else.
pub fn long(value: &Value) -> Result<i64, IndexError> {
    let text = match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let whole = text.split_once('.').map_or(&*text, |(whole, _)| whole);
    java_number::parse_double(&text)
        .and_then(|_| java_number::parse_long(whole))
        .ok_or_else(|| IndexError::illegal_argument(format!("For input string: \"{text}\"")))
}

#[cfg(test)]
mod tests;
