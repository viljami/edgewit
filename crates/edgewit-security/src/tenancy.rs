//! Saved objects per Dashboards tenant (ADR 0091, step 2), as the security plugin's
//! `DashboardsMultitenancySystemIndexHandler` decides it: a request to the Dashboards index (`.kibana`) with a
//! tenant goes to the tenant's own index, `.kibana_<hash>_<name>`, once the tenant permission allows it; a request to
//! another tenant's index is refused. The tenant permission stands in for index permissions on these indices.

pub mod changes;

use self::changes::SignIn;
use crate::{
    Subject,
    model::SecurityConfig,
    tenants::{self, GLOBAL, PRIVATE},
};

/// The actions that only read a tenant; every other action writes.
const READS: [&str; 6] = [
    "indices:admin/get",
    "indices:data/read/get",
    "indices:data/read/search",
    "indices:data/read/msearch",
    "indices:data/read/mget",
    "indices:data/read/mget[shard]",
];

/// The plugin's `config.dynamic.kibana` settings.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dashboards {
    pub multitenancy_enabled: bool,
    pub private_tenant_enabled: bool,
    /// The tenant Dashboards opens first; empty for the global tenant.
    pub default_tenant: String,
    /// The Dashboards index: the global tenant's saved objects, and the prefix of every tenant's index.
    pub index: String,
    /// Dashboards' own server user, whose requests are never sent to a tenant's index.
    pub server_username: String,
    /// The ways to sign in that Dashboards offers; empty for those its own configuration names.
    pub sign_in_options: Vec<SignIn>,
    /// The tenants Dashboards opens for a user who has not chosen one, the first that the user may see.
    pub preferred_tenants: Vec<String>,
}

impl Default for Dashboards {
    /// The plugin's defaults: multitenancy and private tenants on, the global tenant first, `.kibana` and
    /// `kibanaserver`.
    fn default() -> Self {
        Self {
            multitenancy_enabled: true,
            private_tenant_enabled: true,
            default_tenant: String::new(),
            index: ".kibana".to_owned(),
            server_username: "kibanaserver".to_owned(),
            sign_in_options: Vec::new(),
            preferred_tenants: Vec::new(),
        }
    }
}

/// What to do with a request that names one index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Decision {
    /// Not a tenant's request: the usual permission checks decide.
    Continue,
    /// Allowed without index permissions, on the index it names.
    Allow,
    /// Allowed without index permissions, on this tenant index instead of the Dashboards index.
    Replace(String),
    /// Refused, for this reason.
    Deny(&'static str),
}

/// The request of `subject`, which asked for `tenant` (the `securitytenant` header), running `action` on the one index
/// or alias `name`. `alias_of` gives the alias of a concrete index that starts with the Dashboards index, if any.
#[must_use]
pub fn decide(
    (config, dashboards): (&SecurityConfig, &Dashboards),
    subject: &Subject,
    tenant: Option<&str>,
    (action, name): (&str, &str),
    alias_of: impl Fn(&str) -> Option<String>,
) -> Decision {
    if !dashboards.multitenancy_enabled
        || subject.user.name == dashboards.server_username
        || !name.starts_with(&dashboards.index)
    {
        return Decision::Continue;
    }
    let tenant = tenant.filter(|tenant| !tenant.is_empty());
    if tenant == Some(PRIVATE) && !dashboards.private_tenant_enabled {
        return Decision::Deny("The private tenant feature is disabled.");
    }
    let write = !READS.contains(&action);
    let allowed = match tenant {
        None => tenants::allows(config, subject, GLOBAL, write),
        Some(PRIVATE) => true,
        Some(tenant) => tenants::allows(config, subject, tenant, write),
    };
    if !allowed {
        return Decision::Deny("Insufficient privileges for tenant.");
    }
    let own = alias(&dashboards.index, tenant.map(|tenant| own(tenant, subject)));
    if name == dashboards.index {
        return if tenant.is_none() {
            Decision::Allow
        } else {
            Decision::Replace(own)
        };
    }
    if !name.starts_with(&own) {
        return Decision::Deny("Referenced index does not match requested tenant.");
    }
    // The global tenant's name is the Dashboards index itself, so every tenant's index starts with it: a concrete
    // index counts only when its alias is the Dashboards index.
    if tenant.is_none() && name != own && alias_of(name).as_deref() != Some(&dashboards.index) {
        return Decision::Deny("Referenced index does not match requested tenant (global tenant)");
    }
    Decision::Allow
}

/// The tenant's name: the user's own for the private tenant.
fn own<'a>(tenant: &'a str, subject: &'a Subject) -> &'a str {
    if tenant == PRIVATE {
        &subject.user.name
    } else {
        tenant
    }
}

/// The alias of `tenant`'s saved objects, as the plugin names it: `<index>_<Java hashCode>_<name in lowercase
/// letters and digits>`, or `index` itself for the global tenant (`None`).
#[must_use]
pub fn alias(index: &str, tenant: Option<&str>) -> String {
    let Some(tenant) = tenant else {
        return index.to_owned();
    };
    let sanitized: String = tenant
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    format!("{index}_{}_{sanitized}", java_hash(tenant))
}

/// The tenant whose saved objects are in the index or alias `name`, if it is one of a tenant: `<index>_<hash>_<name>`. One
/// that none of `tenants` has belongs to a user, whose private tenant is called `__private__`.
#[must_use]
pub fn tenant_of<'a>(
    index: &str,
    name: &str,
    mut tenants: impl Iterator<Item = &'a String>,
) -> Option<&'a str> {
    let parts: Vec<&str> = name.trim_end_matches('_').split('_').collect();
    let [first, hash, _] = parts.as_slice() else {
        return None;
    };
    if *first != index || hash.parse::<i32>().is_err() {
        return None;
    }
    let found = tenants.find(|tenant| alias(index, Some(tenant)) == parts.join("_"));
    Some(found.map_or("__private__", String::as_str))
}

/// Java's `String.hashCode`: `s[0]*31^(n-1) + … + s[n-1]` over UTF-16 code units, wrapping as an `int`.
#[must_use]
pub fn java_hash(text: &str) -> i32 {
    text.encode_utf16().fold(0_i32, |hash, unit| {
        hash.wrapping_mul(31).wrapping_add(i32::from(unit))
    })
}

#[cfg(test)]
mod tests;
