//! A read that names the `version` of the document it expects, and is refused when the document has another; and a write
//! that brings the document's version from another system (ADR 0303).
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
};

/// OpenSearch's `MATCH_ANY`: every version will do.
const ANY: i64 = -3;

/// OpenSearch's `MATCH_DELETED`: there must be no document.
const MISSING: i64 = -4;

/// What OpenSearch says of a write with a `version` that it is to count itself.
pub const NOT_INTERNAL: &str = "internal versioning can not be used for optimistic concurrency control. Please use \
     `if_seq_no` and `if_primary_term` instead";

/// The version that another system gave a document. A write with an older one than the document has is late, and refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct External {
    version: u64,
    /// `external_gte`: a write with the version that the document has replaces it.
    takes_equal: bool,
    index: String,
    uuid: String,
}

impl External {
    /// The version that document `id` gets, which had `previous`, deleted or not.
    ///
    /// # Errors
    ///
    /// OpenSearch's `version_conflict_engine_exception` for a write that is late.
    pub fn after(&self, id: &str, previous: Option<u64>) -> Result<u64, IndexError> {
        let version = self.version;
        let (is_late, why) = if self.takes_equal {
            (previous > Some(version), "higher than")
        } else {
            (previous >= Some(version), "higher or equal to")
        };
        let Some(current) = previous.filter(|_| is_late) else {
            return Ok(version);
        };
        Err(IndexError::of_document(
            ErrorKind::VersionConflictEngineException,
            format!(
                "[{id}]: version conflict, current version [{current}] is {why} the one provided [{version}]"
            ),
            &self.index,
            &self.uuid,
        ))
    }
}

/// The `version` and `version_type` of a read or a write.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct IfVersion {
    version: Option<i64>,
    kind: Kind,
}

/// A `version_type`. All of them compare the same way on a read; they differ in the versions they allow.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Kind {
    #[default]
    Internal,
    External,
    ExternalGte,
}

impl IfVersion {
    /// Takes `version`.
    pub fn set_version(&mut self, version: i64) {
        self.version = Some(version).filter(|version| *version != ANY);
    }

    /// Takes `version_type`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for one it does not know.
    pub fn set_type(&mut self, name: &str) -> Result<(), IndexError> {
        self.kind = match name {
            "internal" => Kind::Internal,
            "external" | "external_gt" => Kind::External,
            "external_gte" => Kind::ExternalGte,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "No version type match [{name}]"
                )));
            }
        };
        Ok(())
    }

    /// Takes the version that a script left: without one, the write is one that Edgewit counts itself.
    pub fn replace(&mut self, version: Option<i64>) {
        match version {
            Some(version) => self.set_version(version),
            None => *self = Self::default(),
        }
    }

    /// Whether another system counts the versions.
    #[must_use]
    pub fn is_external(self) -> bool {
        self.kind != Kind::Internal
    }

    /// Whether a write that Edgewit counts names a version, which none may.
    #[must_use]
    pub fn is_explicit(self) -> bool {
        self.version.is_some_and(|version| version != MISSING)
    }

    /// Whether a write asks for anything of the version.
    #[must_use]
    pub fn is_given(self) -> bool {
        self != Self::default()
    }

    /// Whether a write asks that there is no document.
    #[must_use]
    pub fn wants_none(self) -> bool {
        !self.is_external() && self.version == Some(MISSING)
    }

    /// This `version_type` with the `version` of a document that is copied. Edgewit counts the copy's itself unless
    /// another system does.
    #[must_use]
    pub fn of(self, version: u64) -> Self {
        let version = i64::try_from(version).ok().filter(|_| self.is_external());
        Self { version, ..self }
    }

    /// The version and the `version_type` as a request writes them, when another system counts.
    #[must_use]
    pub fn named(self) -> Option<(i64, &'static str)> {
        let kind = match self.kind {
            Kind::Internal => return None,
            Kind::External => "external",
            Kind::ExternalGte => "external_gte",
        };
        Some((self.version?, kind))
    }

    /// What a write asks of `meta`'s document when another system counts its versions.
    #[must_use]
    pub fn external(self, meta: &IndexMeta) -> Option<External> {
        let version = self.version.filter(|_| self.is_external())?;
        Some(External {
            version: u64::try_from(version).ok()?,
            takes_equal: self.kind == Kind::ExternalGte,
            index: meta.name.clone(),
            uuid: meta.uuid.clone(),
        })
    }

    /// What OpenSearch's validation of a write says of the version.
    #[must_use]
    pub fn failures(self) -> Vec<String> {
        let mut failures = Vec::new();
        let version = self.version.unwrap_or(ANY);
        let is_special = !self.is_external() && matches!(version, ANY | MISSING);
        if version < self.least() && !is_special {
            failures.push(self.illegal(version));
        }
        if !self.is_external() && self.is_explicit() {
            failures.push(NOT_INTERNAL.to_owned());
        }
        failures
    }

    /// The lowest version that a document of its type has.
    fn least(self) -> i64 {
        i64::from(!self.is_external())
    }

    fn illegal(self, version: i64) -> String {
        let name = match self.kind {
            Kind::Internal => "INTERNAL",
            Kind::External => "EXTERNAL",
            Kind::ExternalGte => "EXTERNAL_GTE",
        };
        format!("illegal version value [{version}] for version type [{name}]")
    }

    /// Refuses a version that no document of its type has.
    ///
    /// # Errors
    ///
    /// OpenSearch's `action_request_validation_exception`.
    pub fn validate(self) -> Result<(), IndexError> {
        match self.version {
            Some(version) if version < self.least() => {
                Err(IndexError::validation(&self.illegal(version)))
            }
            _ => Ok(()),
        }
    }

    /// Refuses document `id` of `meta` when it is at `current` and the read expects another version.
    ///
    /// # Errors
    ///
    /// OpenSearch's `version_conflict_engine_exception`.
    pub fn check(self, meta: &IndexMeta, id: &str, current: u64) -> Result<(), IndexError> {
        match self.version {
            Some(expected) if u64::try_from(expected) != Ok(current) => {
                Err(IndexError::of_document(
                    ErrorKind::VersionConflictEngineException,
                    format!(
                        "[{id}]: version conflict, current version [{current}] is different than the one provided \
                         [{expected}]"
                    ),
                    &meta.name,
                    &meta.uuid,
                ))
            }
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests;
