//! `security.restapi_endpoints_disabled.*` (`plugins.security.restapi.endpoints_disabled.*`): requests of the security REST
//! API that a role which may use it may not make (ADR 0515).

use std::collections::{BTreeMap, BTreeSet};

use serde::Deserialize;

/// The endpoints, with OpenSearch's names and in its order.
pub const ENDPOINTS: [&str; 22] = [
    "ACCOUNT",
    "ACTIONGROUPS",
    "AUDIT",
    "CACHE",
    "CONFIG",
    "ROLES",
    "ROLESMAPPING",
    "INTERNALUSERS",
    "SYSTEMINFO",
    "PERMISSIONSINFO",
    "AUTHTOKEN",
    "TENANTS",
    "RATELIMITERS",
    "MIGRATE",
    "VALIDATE",
    "ALLOWLIST",
    "NODESDN",
    "SSL",
    "RESOURCE_SHARING",
    "APITOKENS",
    "VIEW_VERSION",
    "ROLLBACK_VERSION",
];

/// The methods, in OpenSearch's order.
pub const METHODS: [&str; 9] = [
    "GET", "POST", "PUT", "DELETE", "OPTIONS", "HEAD", "PATCH", "TRACE", "CONNECT",
];

/// The name that stands for every user in place of a role.
const EVERYBODY: &str = "global";

/// Endpoints and methods, by their places in [`ENDPOINTS`] and [`METHODS`].
pub type Requests = BTreeSet<(usize, usize)>;

/// The requests that are switched off, by role.
#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize)]
#[serde(try_from = "BTreeMap<String, BTreeMap<String, Vec<String>>>")]
pub struct Disabled {
    roles: BTreeMap<String, Requests>,
    everybody: Requests,
}

impl TryFrom<BTreeMap<String, BTreeMap<String, Vec<String>>>> for Disabled {
    type Error = String;

    fn try_from(given: BTreeMap<String, BTreeMap<String, Vec<String>>>) -> Result<Self, String> {
        let mut disabled = Self::default();
        for (role, endpoints) in given {
            if endpoints.is_empty() {
                continue;
            }
            let mut requests = Requests::new();
            for (endpoint, methods) in endpoints {
                let at = place(&ENDPOINTS, &endpoint)
                    .ok_or_else(|| format!("{role}: there is no endpoint [{endpoint}]"))?;
                for method in methods {
                    if method.trim() == "*" {
                        requests.extend((0..METHODS.len()).map(|method| (at, method)));
                        continue;
                    }
                    let method = place(&METHODS, &method)
                        .ok_or_else(|| format!("{role}.{endpoint}: no method [{method}]"))?;
                    requests.insert((at, method));
                }
            }
            if role == EVERYBODY {
                disabled.everybody = requests;
            } else {
                disabled.roles.insert(role, requests);
            }
        }
        Ok(disabled)
    }
}

impl Disabled {
    /// The roles that have a list of their own.
    pub fn roles(&self) -> impl Iterator<Item = &str> {
        self.roles.keys().map(String::as_str)
    }

    /// The requests that nobody may make.
    #[must_use]
    pub fn of_everybody(&self) -> &Requests {
        &self.everybody
    }

    /// The requests that a user with `roles` may not make: those that each of its roles with a list switches off, and
    /// those of everybody.
    pub fn of<'a>(&self, roles: impl IntoIterator<Item = &'a String>) -> Requests {
        let lists = roles.into_iter().filter_map(|role| self.roles.get(role));
        let shared = lists.cloned().reduce(|shared, list| &shared & &list);
        &shared.unwrap_or_default() | &self.everybody
    }
}

/// Every request there is.
#[must_use]
pub fn all() -> Requests {
    (0..ENDPOINTS.len())
        .flat_map(|endpoint| (0..METHODS.len()).map(move |method| (endpoint, method)))
        .collect()
}

/// The place of `name` in `names`, in any case.
#[must_use]
pub fn place(names: &[&str], name: &str) -> Option<usize> {
    names.iter().position(|one| one.eq_ignore_ascii_case(name))
}

#[cfg(test)]
mod tests;
