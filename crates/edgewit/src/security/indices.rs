//! Index permissions for an index expression from a path (`logs-*,metrics`): the indices the request reaches, as
//! [`Catalog::resolve`] finds them, must each be allowed. An alias or a data stream is allowed by a permission on its
//! name or on all of its indices, and a backing index by one on its data stream. A pattern that matches no index yet is allowed only inside a granted pattern. A missing index is
//! checked by its name; a write that would create it also needs `indices:admin/create`.

use edgewit_core::catalog::{Catalog, with_hidden};
use edgewit_security::{action::CREATE_INDEX, privileges::Privileges};

/// The search actions, whose `cluster:index` parts a remote cluster checks.
const SEARCHES: &[&str] = &[
    "indices:data/read/search",
    "indices:data/read/search/template",
    "indices:data/read/rank_eval",
];

/// The actions that list aliases.
const ALIASES: &[&str] = &["indices:admin/aliases/get", "indices:admin/aliases/exists"];

/// The actions of `action` (and of creating the index, for a write that `creates`) that `privileges` lack on
/// `expression`.
#[must_use]
pub fn missing(
    catalog: &Catalog,
    privileges: &Privileges,
    action: &'static str,
    expression: &str,
    creates: bool,
) -> Vec<&'static str> {
    let mut missing = Vec::new();
    // Listing aliases shows those of hidden indices without being asked.
    let expression = if ALIASES.contains(&action) {
        &with_hidden(expression)
    } else {
        expression
    };
    for part in expression
        .split(',')
        .filter(|part| !part.is_empty() && !remote(action, part))
    {
        let (allowed, absent) = check_part(catalog, privileges, action, part);
        if !allowed {
            missing.push(action);
        }
        if absent && creates && !privileges.allows_index(CREATE_INDEX, part) {
            missing.push(CREATE_INDEX);
        }
    }
    missing.dedup();
    missing
}

/// Whether `part` of a search names a remote cluster's indices, `cluster:index`: that cluster checks them with its
/// own roles (ADR 0086), as OpenSearch leaves them out of the local check. No local index or alias name holds `:`.
fn remote(action: &str, part: &str) -> bool {
    SEARCHES.contains(&action) && !part.starts_with('<') && part.contains(':')
}

/// Whether `action` is allowed on `part`, and whether `part` names no index, alias or data stream.
fn check_part(
    catalog: &Catalog,
    privileges: &Privileges,
    action: &str,
    part: &str,
) -> (bool, bool) {
    // A permission on a data stream covers its backing indices.
    let index = |name: &str| {
        privileges.allows_index(action, name)
            || catalog.get(name).is_some_and(|meta| {
                meta.stream()
                    .is_some_and(|stream| privileges.allows_index(action, stream))
            })
    };
    let all = |names: &[String]| names.iter().all(|name| index(name));
    let glob = part == "_all" || part.contains('*');
    match catalog.resolve(part) {
        Ok(names) if glob && names.is_empty() => (privileges.allows_pattern(action, part), false),
        Ok(names) if glob => (all(&names), false),
        Ok(_) if catalog.contains(part) => (index(part), false),
        Ok(names) => (privileges.allows_index(action, part) || all(&names), false),
        Err(_) => (privileges.allows_index(action, part), true),
    }
}

#[cfg(test)]
mod tests;
