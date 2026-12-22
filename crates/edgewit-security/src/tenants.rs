//! OpenSearch Dashboards tenants (ADR 0091): named spaces of saved objects. `tenants.yml` defines them, with the
//! built-in `global_tenant`; a role's `tenant_permissions` give its users read or write access to the tenants their
//! patterns match; and every user has a private tenant of its own. A request picks one with the `securitytenant`
//! header (or `security_tenant`), as Dashboards sends it.
//! <https://docs.opensearch.org/latest/security/multi-tenancy/tenant-index/>

use std::collections::BTreeMap;

use crate::{Subject, model::SecurityConfig};

/// The permission `kibana_all_write` stands for: a tenant grant that includes it writes.
pub const WRITE_ACTION: &str = "kibana:saved_objects/*/write";

/// The built-in tenant every Dashboards user shares.
pub const GLOBAL: &str = "global_tenant";

/// The `securitytenant` value that picks the user's private tenant.
pub const PRIVATE: &str = "__user__";

/// The request headers that pick a tenant, in the order OpenSearch reads them.
pub const HEADERS: [&str; 2] = ["securitytenant", "security_tenant"];

/// The tenant a request asks for: the first of [`HEADERS`] it sends, read with `header`, as it was sent.
#[must_use]
pub fn requested<'a>(header: impl Fn(&str) -> Option<&'a str>) -> Option<&'a str> {
    HEADERS.into_iter().find_map(header)
}

/// The role that, in OpenSearch, reads and writes the global tenant when no grant names it.
const DASHBOARDS_USER: &str = "kibana_user";

/// Whether `subject` may read the tenant `name` of `config`, or write it when `write`. The private tenant is not
/// one of `config`'s: its owner always has it.
#[must_use]
pub fn allows(config: &SecurityConfig, subject: &Subject, name: &str, write: bool) -> bool {
    if !config.tenants.contains_key(name) {
        return false;
    }
    let privileges = &subject.privileges;
    if privileges.allows_tenant(name, write) {
        return true;
    }
    // OpenSearch's legacy rule, which its default privilege evaluation keeps: `kibana_user` reads and writes the
    // global tenant unless a grant gives it read access there.
    name == GLOBAL
        && subject.roles().contains(DASHBOARDS_USER)
        && !privileges.allows_tenant(GLOBAL, false)
}

/// The tenants `subject` can use, as `authinfo` and `account` show them: each tenant it may read, `true` when it may
/// also write, and its private tenant, under its own name, `true`.
#[must_use]
pub fn map(config: &SecurityConfig, subject: &Subject) -> BTreeMap<String, bool> {
    let mut out: BTreeMap<String, bool> = config
        .tenants
        .keys()
        .filter_map(|name| {
            if allows(config, subject, name, true) {
                Some((name.clone(), true))
            } else {
                allows(config, subject, name, false).then(|| (name.clone(), false))
            }
        })
        .collect();
    out.insert(subject.user.name.clone(), true);
    out
}

#[cfg(test)]
mod tests;
