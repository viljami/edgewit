//! A read that names the `version` of the document it expects, and is refused when the document has another.
//! <https://docs.opensearch.org/3.10/api-reference/document-apis/get-documents/>

use crate::{
    catalog::IndexMeta,
    error::{ErrorKind, IndexError},
};

/// OpenSearch's `MATCH_ANY`: every version will do.
const ANY: i64 = -3;

/// A read's `version` and `version_type`.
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

    /// Refuses a version that no document of its type has.
    ///
    /// # Errors
    ///
    /// OpenSearch's `action_request_validation_exception`.
    pub fn validate(self) -> Result<(), IndexError> {
        let (least, name) = match self.kind {
            Kind::Internal => (1, "INTERNAL"),
            Kind::External => (0, "EXTERNAL"),
            Kind::ExternalGte => (0, "EXTERNAL_GTE"),
        };
        match self.version {
            Some(version) if version < least => Err(IndexError::validation(&format!(
                "illegal version value [{version}] for version type [{name}]"
            ))),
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
