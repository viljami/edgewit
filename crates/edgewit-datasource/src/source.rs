//! What a data source is: where a server is, how it is signed in to, and who may ask it.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use crate::Fault;

mod given;
mod login;

pub use given::{Given, own};
pub use login::{Login, Part};

/// The name of Edgewit's own indices as a source.
pub const OWN: &str = "@opensearch";

/// What the results of a source are kept in by default, and how the names of others start.
const RESULTS: &str = "query_execution_result";

/// The longest name of an index of results, and the longest value that a source needs.
const LONGEST_INDEX: usize = 255;
const LONGEST: usize = 1000;

/// What the names of secrets end with.
const SECRETS: [&str; 4] = [
    "auth.username",
    "auth.password",
    "auth.access_key",
    "auth.secret_key",
];

/// A data source. Every one is a Prometheus server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Source {
    pub name: String,
    pub description: String,
    pub allowed_roles: Vec<String>,
    /// Where the server is and how it is signed in to, secrets included.
    pub properties: BTreeMap<String, String>,
    /// The index that OpenSearch keeps the results of Spark in, which nothing here writes.
    pub result_index: String,
    pub is_active: bool,
}

impl Source {
    /// The source as the API shows it, without its secrets.
    #[must_use]
    pub fn shown(&self) -> Value {
        let properties = self.properties.iter();
        let properties: Map<String, Value> = properties
            .filter(|(name, _)| !SECRETS.iter().any(|secret| name.ends_with(secret)))
            .map(|(name, value)| (name.clone(), value.clone().into()))
            .collect();
        json!({
            "name": self.name,
            "description": self.description,
            "connector": "PROMETHEUS",
            "allowedRoles": self.allowed_roles,
            "properties": properties,
            "resultIndex": self.result_index,
            "status": if self.is_active { "ACTIVE" } else { "DISABLED" },
        })
    }

    /// Where `part` of the server is.
    #[must_use]
    pub fn address(&self, part: Part) -> String {
        let property = |name: &str| {
            let address = self.properties.get(name)?;
            Some(address.strip_suffix('/').unwrap_or(address).to_owned())
        };
        let own = || property("prometheus.uri").unwrap_or_default();
        match part {
            Part::Queries => own(),
            Part::Ruler => property("prometheus.ruler.uri").unwrap_or_else(own),
            Part::Alertmanager => {
                property("alertmanager.uri").unwrap_or_else(|| own() + "/alertmanager")
            }
        }
    }

    /// Every address of the source, without the names of the properties that they are in.
    #[must_use]
    pub fn addresses(&self) -> Vec<&str> {
        ["prometheus.uri", "prometheus.ruler.uri", "alertmanager.uri"]
            .iter()
            .filter_map(|name| self.properties.get(*name))
            .map(String::as_str)
            .collect()
    }

    /// Refuses a source that misses something a server is asked with.
    ///
    /// # Errors
    ///
    /// A property that is missing or too long, and another way to sign in than those of [`Login`].
    pub fn check(&self) -> Result<(), Fault> {
        login::check(&self.properties)
    }

    /// Whether somebody with `roles` may ask it; whoever has no roles at all is asked for none.
    ///
    /// # Errors
    ///
    /// The roles are none of those that the source allows, or it is turned off.
    pub fn admit(&self, roles: Option<&[String]>) -> Result<(), Fault> {
        if !self.is_active {
            let why = format!("Datasource {} is disabled.", self.name);
            return Err(Fault::new(400, "DatasourceDisabledException", why));
        }
        let is_allowed = |role: &String| role == "all_access" || self.allowed_roles.contains(role);
        if roles.is_none_or(|roles| roles.iter().any(is_allowed)) {
            return Ok(());
        }
        Err(Fault::new(
            403,
            "OpenSearchSecurityException",
            format!(
                "User is not authorized to access datasource {}. User should be mapped to any of the roles in [{}] for access.",
                self.name,
                self.allowed_roles.join(", ")
            ),
        ))
    }

    /// The index of the results of a source called `name`.
    fn results_of(name: &str) -> String {
        let named = format!("{RESULTS}_{}", name.to_lowercase());
        let kept = named.chars().take(LONGEST_INDEX);
        kept.filter(|letter| is_of_index(*letter)).collect()
    }
}

/// Whether the name of an index of results can have `letter`.
fn is_of_index(letter: char) -> bool {
    letter.is_ascii_lowercase() || letter.is_ascii_digit() || matches!(letter, '-' | '_')
}

#[cfg(test)]
mod tests;
