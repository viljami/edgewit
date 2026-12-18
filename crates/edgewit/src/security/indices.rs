//! Index permissions for an index expression from a path (`logs-*,metrics`): the indices the request reaches, as
//! [`Catalog::resolve`] finds them, must each be allowed. An alias is allowed by a permission on its name or on all of
//! its indices. A pattern that matches no index yet is allowed only inside a granted pattern. A missing index is
//! checked by its name; a write that would create it also needs `indices:admin/create`.

use edgewit_core::catalog::Catalog;
use edgewit_security::{action::CREATE_INDEX, privileges::Privileges};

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
    for part in expression.split(',').filter(|part| !part.is_empty()) {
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

/// Whether `action` is allowed on `part`, and whether `part` names no index or alias.
fn check_part(
    catalog: &Catalog,
    privileges: &Privileges,
    action: &str,
    part: &str,
) -> (bool, bool) {
    let all = |names: &[String]| {
        names
            .iter()
            .all(|name| privileges.allows_index(action, name))
    };
    let glob = part == "_all" || part.contains('*');
    match catalog.resolve(part) {
        Ok(names) if glob && names.is_empty() => (privileges.allows_pattern(action, part), false),
        Ok(names) if glob => (all(&names), false),
        Ok(_) if catalog.contains(part) => (privileges.allows_index(action, part), false),
        Ok(names) => (privileges.allows_index(action, part) || all(&names), false),
        Err(_) => (privileges.allows_index(action, part), true),
    }
}
