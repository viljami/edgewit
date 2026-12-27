//! An authenticated user and the roles mapped to it (`roles_mapping.yml`), as OpenSearch maps them with its default
//! `roles_mapping_resolution: MAPPING_ONLY`: a backend role is never a role by itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt,
    net::IpAddr,
};

use crate::{
    model::{InternalUser, SecurityConfig},
    pattern::Patterns,
};

/// What the names of attributes start with that do not come from an internal user.
const SOURCES: &[&str] = &["attr.jwt.", "attr.ldap.", "attr.proxy.", "ldap."];

/// Who sent a request. Serialized only to send it to the other nodes of a cluster over the mutual-TLS transport.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct User {
    pub name: String,
    pub backend_roles: Vec<String>,
    pub attributes: BTreeMap<String, String>,
    /// The roles given to the user directly (`opendistro_security_roles`).
    pub security_roles: Vec<String>,
}

impl User {
    /// The user `name` as `internal` defines it.
    #[must_use]
    pub fn internal(name: &str, internal: &InternalUser) -> Self {
        Self {
            name: name.to_owned(),
            backend_roles: internal.backend_roles.clone(),
            attributes: internal.attributes.clone(),
            security_roles: internal.opendistro_security_roles.clone(),
        }
    }

    /// Who sends a request without credentials, where that is allowed.
    #[must_use]
    pub fn anonymous() -> Self {
        Self {
            name: "opendistro_security_anonymous".to_owned(),
            backend_roles: vec!["opendistro_security_anonymous_backendrole".to_owned()],
            attributes: BTreeMap::new(),
            security_roles: Vec::new(),
        }
    }

    /// Whether the name is one that only Edgewit itself gives, to API keys, or OpenSearch to plugins. Nobody signs in with
    /// it elsewhere.
    #[must_use]
    pub fn is_reserved(&self) -> bool {
        ["token:", "plugin:"]
            .iter()
            .any(|prefix| self.name.starts_with(prefix))
    }

    /// The user's attributes under the names OpenSearch lists them by and roles use them by: `attr.internal.<name>` for
    /// an internal user's, `attr.jwt.<claim>` for those of a token, `attr.ldap.<name>` for those of a directory, `attr.proxy.<name>` for those that a proxy names.
    pub fn named_attributes(&self) -> impl Iterator<Item = (String, &str)> {
        self.attributes.iter().map(|(name, value)| {
            let is_whole = SOURCES.iter().any(|source| name.starts_with(source));
            let name = if is_whole {
                name.clone()
            } else {
                format!("attr.internal.{name}")
            };
            (name, value.as_str())
        })
    }

    /// The roles `config` maps to this user for a request from `host`: its own roles, and those of every mapping that
    /// names the user, one of its backend roles, all of its `and_backend_roles`, or the host.
    #[must_use]
    pub fn mapped_roles(&self, config: &SecurityConfig, host: Option<IpAddr>) -> BTreeSet<String> {
        let host = host.map(|host| host.to_string());
        let mut roles: BTreeSet<String> = self.security_roles.iter().cloned().collect();
        for (role, mapping) in &config.roles_mapping {
            let users = Patterns::new(mapping.users.iter().map(String::as_str));
            let backend = Patterns::new(mapping.backend_roles.iter().map(String::as_str));
            let hosts = Patterns::new(mapping.hosts.iter().map(String::as_str));
            let all_backend = !mapping.and_backend_roles.is_empty()
                && mapping
                    .and_backend_roles
                    .iter()
                    .all(|wanted| self.backend_roles.contains(wanted));
            if users.matches(&self.name)
                || self.backend_roles.iter().any(|role| backend.matches(role))
                || all_backend
                || host.as_deref().is_some_and(|host| hosts.matches(host))
            {
                roles.insert(role.clone());
            }
        }
        roles
    }
}

/// As OpenSearch writes a user in its errors: `User [name=kirk, backend_roles=[captain], requestedTenant=null]`.
impl fmt::Display for User {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "User [name={}, backend_roles=[{}], requestedTenant=null]",
            self.name,
            self.backend_roles.join(", ")
        )
    }
}

#[cfg(test)]
mod tests;
