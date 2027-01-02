//! Index permissions for an index expression from a path (`logs-*,metrics`): the indices the request reaches, as
//! [`Catalog::resolve`] finds them, must each be allowed. An alias or a data stream is allowed by a permission on its
//! name or on all of its indices, and a backing index by one on its data stream. A pattern that matches no index yet is allowed only inside a granted pattern. A missing index is
//! checked by its name; a write that would create it also needs `indices:admin/create`.

use edgewit_core::catalog::{Catalog, Part, parts, with_hidden};
use edgewit_security::{action::CREATE_INDEX, privileges::Privileges};

/// The search actions, whose `cluster:index` parts a remote cluster checks.
const SEARCHES: &[&str] = &[
    "indices:data/read/search",
    "indices:data/read/search/template",
    "indices:data/read/rank_eval",
];

/// The action that lists aliases.
pub(super) const ALIASES: &str = "indices:admin/aliases/get";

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
    let expression = if action == ALIASES {
        &with_hidden(expression)
    } else {
        expression
    };
    for (at, part) in parts(expression).enumerate() {
        // An exclusion takes away from what is asked for, so it needs no permission.
        if part.excluded || part.text.is_empty() || remote(action, part.text) {
            continue;
        }
        let part = part.text;
        let later = parts(expression).skip(at + 1);
        let (allowed, absent) = check_part(catalog, privileges, action, (part, later));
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
pub(super) fn remote(action: &str, part: &str) -> bool {
    SEARCHES.contains(&action) && !part.starts_with('<') && part.contains(':')
}

/// Whether `privileges` allow `action` on the index `name`. A permission on a data stream covers its backing indices.
pub(super) fn allows(catalog: &Catalog, privileges: &Privileges, action: &str, name: &str) -> bool {
    if privileges.forbids(action, name) {
        return false;
    }
    privileges.allows_index(action, name)
        || catalog.get(name).is_some_and(|meta| {
            meta.stream()
                .is_some_and(|stream| privileges.allows_index(action, stream))
        })
}

/// Whether `action` is allowed on `part`, and whether `part` names no index, alias or data stream. The exclusions
/// among the `later` parts take indices out of a wildcard.
fn check_part<'a>(
    catalog: &Catalog,
    privileges: &Privileges,
    action: &str,
    (part, later): (&str, impl Iterator<Item = Part<'a>>),
) -> (bool, bool) {
    let index = |name: &str| allows(catalog, privileges, action, name);
    let all = |names: &[String]| names.iter().all(|name| index(name));
    let glob = part == "_all" || part.contains('*');
    if glob {
        let mut expression = part.to_owned();
        for excluded in later.filter(|part| part.excluded) {
            expression.push(',');
            expression.push_str(&excluded.to_string());
        }
        let known = catalog.known(&expression).unwrap_or_default();
        let names = catalog.resolve(&known).unwrap_or_default();
        let allowed = if names.is_empty() {
            privileges.allows_pattern(action, part)
        } else {
            all(&names)
        };
        return (allowed, false);
    }
    match catalog.resolve(part) {
        Ok(_) if catalog.contains(part) => (index(part), false),
        Ok(names) => {
            let forbidden = names.iter().any(|name| privileges.forbids(action, name));
            let allowed = privileges.allows_index(action, part) && !forbidden;
            (allowed || all(&names), false)
        }
        Err(_) => {
            let allowed =
                privileges.allows_index(action, part) && !privileges.forbids(action, part);
            (allowed, true)
        }
    }
}

#[cfg(test)]
mod tests;
