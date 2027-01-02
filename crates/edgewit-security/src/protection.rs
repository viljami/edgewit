//! Protected indices (`plugins.security.protected_indices.*`): only users with one of some roles change them or see
//! their documents, whatever the permissions of the others say.
//! <https://docs.opensearch.org/latest/security/configuration/system-indices/>

use std::collections::BTreeSet;

use crate::pattern::Patterns;

/// What only the roles of a protected index may do with it.
const CHANGES: &[&str] = &[
    "indices:data/write",
    "indices:admin/delete",
    "indices:admin/mapping/delete",
    "indices:admin/mapping/put",
    "indices:admin/freeze",
    "indices:admin/settings/update",
    "indices:admin/close",
    "cluster:admin/snapshot/restore",
];

/// The action that changes aliases. Listing them has a longer name, and is allowed.
const ALIASES: &str = "indices:admin/aliases";

/// Which indices are protected, and for whom.
#[derive(Debug, Clone, Default)]
pub struct Protection {
    indices: Patterns,
    roles: Patterns,
}

impl Protection {
    /// The indices that fit `indices` are for the roles that fit `roles`.
    #[must_use]
    pub fn new(indices: &[String], roles: &[String]) -> Self {
        Self {
            indices: Patterns::new(indices.iter().map(String::as_str)),
            roles: Patterns::new(roles.iter().map(String::as_str)),
        }
    }

    /// The indices that users with `roles` must leave alone.
    #[must_use]
    pub(crate) fn against(&self, roles: &BTreeSet<String>) -> Patterns {
        if roles.iter().any(|role| self.roles.matches(role)) {
            Patterns::default()
        } else {
            self.indices.clone()
        }
    }
}

/// Whether `action` changes an index or its documents.
#[must_use]
pub(crate) fn changes(action: &str) -> bool {
    action == ALIASES || CHANGES.iter().any(|prefix| action.starts_with(prefix))
}

#[cfg(test)]
mod tests;
