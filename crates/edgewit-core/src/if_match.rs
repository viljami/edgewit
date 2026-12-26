//! Optimistic concurrency (ADR 0105): a write that says which version of the document it was made from, by the
//! `_seq_no` and `_primary_term` a read returned, and is refused when the document has changed since. With the other
//! conditions of a write: its `version` from another system and `require_alias` (ADR 0303).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/index-document/>

use serde_json::Value;

use crate::{
    catalog::{Catalog, IndexMeta},
    error::{ErrorKind, IndexError},
    if_version::IfVersion,
    java_number,
    shard::{Change, Decide},
    store::StoredDoc,
};

/// OpenSearch's `UNASSIGNED_SEQ_NO`, which its clients may send for "no condition".
const UNASSIGNED: i64 = -2;

/// What a write asks of the document it changes, and of the name it is sent to. Its `if_seq_no` and `if_primary_term`
/// are as given: either may be missing until [`IfMatch::failure`] is asked.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IfMatch {
    seq_no: Option<u64>,
    /// 0 when not given, as in OpenSearch.
    primary_term: u64,
    /// `version` and `version_type`.
    pub version: IfVersion,
    /// `require_alias`: the write is to go through an alias.
    pub alias_only: bool,
}

impl IfMatch {
    /// The condition that the document is still the one with `seq_no` and `primary_term`.
    #[must_use]
    pub fn of(seq_no: u64, primary_term: u64) -> Self {
        Self {
            seq_no: Some(seq_no),
            primary_term,
            ..Self::default()
        }
    }

    /// A write that is only held to `version`.
    #[must_use]
    pub fn at(version: IfVersion) -> Self {
        Self {
            version,
            ..Self::default()
        }
    }

    /// What is left of it for a document whose id is generated, which has no version to compare with.
    #[must_use]
    pub fn unnamed(self) -> Self {
        Self {
            alias_only: self.alias_only,
            ..Self::default()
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

    /// Checks the condition of an index (`create` false), create or delete request, which names its document or not.
    ///
    /// # Errors
    ///
    /// OpenSearch's `action_request_validation_exception` for half a condition, and for any on a create.
    pub fn validate(self, create: bool, is_named: bool) -> Result<(), IndexError> {
        let has_match = self.seq_no.is_some() || self.primary_term != 0;
        let (is_external, is_explicit) = (self.version.is_external(), self.version.is_explicit());
        let refused = [
            (is_external, "only support internal versioning"),
            (is_explicit, "do not support explicit versions"),
            (has_match, "do not support compare and set"),
        ];
        if create && let Some((_, why)) = refused.iter().find(|(applies, _)| *applies) {
            return Err(IndexError::validation(&format!(
                "create operations {why}. use index instead"
            )));
        }
        let mut failures = Vec::new();
        if !is_named && (is_external || is_explicit) {
            failures.push("an id must be provided if version type or value are set".to_owned());
        }
        failures.extend(self.version.failures());
        if self.seq_no.is_some() && self.version.is_given() {
            failures.push("compare and write operations can not use versioning".to_owned());
        }
        failures.extend(self.failure());
        if failures.is_empty() {
            return Ok(());
        }
        Err(IndexError::validations(&failures))
    }

    /// Refuses `name` when the write is to go through an alias and `catalog` knows none of that name.
    ///
    /// # Errors
    ///
    /// OpenSearch's `index_not_found_exception`.
    pub fn check_alias(self, catalog: &Catalog, name: &str) -> Result<(), IndexError> {
        if !self.alias_only || catalog.is_alias(name) {
            return Ok(());
        }
        let missing = IndexError::not_found(name);
        let reason = format!(
            "{} and [require_alias] request flag is [true] and [{name}] is not an alias",
            missing.reason
        );
        Err(IndexError {
            reason,
            resource_type: None,
            ..missing
        })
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
        let (index, uuid, id) = (meta.name.clone(), meta.uuid.clone(), id.to_owned());
        if let Some(external) = self.version.external(meta) {
            return Box::new(move |current| {
                Ok(Change::Versioned(Box::new((external, decide(current)?))))
            });
        }
        if self.version.wants_none() {
            return Box::new(move |current| {
                let change = decide(current)?;
                current.map_or(Ok(change), |doc| {
                    Err(IndexError::document_exists(&id, doc.version, &index, &uuid))
                })
            });
        }
        let Some(seq_no) = self.seq_no else {
            return decide;
        };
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
