//! Users whom a client certificate names (`clientcert`).
//! <https://docs.opensearch.org/latest/security/authentication-backends/client-auth/>

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    certificate::{Alternative, Certificate},
    pattern::{Pattern, Patterns},
    user::User,
};

/// How many alternative names of a certificate count at most, as in OpenSearch.
const ALTERNATIVES: usize = 16;

/// Which part of a certificate names a user or the roles.
#[derive(Debug, Clone)]
enum Attribute {
    /// The parts of the subject of this type.
    Subject(String),
    /// The subject alternative names of this kind that match the pattern, in lower case.
    Alternative(Alternative, Pattern),
}

#[derive(Debug, Clone)]
pub struct ClientCert {
    user: Option<Attribute>,
    roles: Option<Attribute>,
    skipped: Patterns,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    username_attribute: Option<String>,
    roles_attribute: Option<String>,
    #[serde(default)]
    skip_users: Vec<String>,
}

impl ClientCert {
    /// The domain that `config` describes.
    ///
    /// # Errors
    ///
    /// A setting that is unknown or cannot be used.
    pub fn new(config: Map<String, Value>) -> Result<Self, String> {
        let settings: Settings =
            serde_json::from_value(Value::Object(config)).map_err(|err| err.to_string())?;
        let attribute = |name: &str, text: Option<String>| {
            let read = text.as_deref().map(Attribute::new).transpose();
            read.map(Option::flatten)
                .map_err(|why| format!("{name}: {why}"))
        };
        Ok(Self {
            user: attribute("username_attribute", settings.username_attribute)?,
            roles: attribute("roles_attribute", settings.roles_attribute)?,
            skipped: Patterns::new(settings.skip_users.iter().map(String::as_str)),
        })
    }

    /// The user that `certificate` names: with its whole subject if the attribute for the name is not in it. `None` for one
    /// to skip, or an empty name.
    #[must_use]
    pub fn user(&self, certificate: &Certificate) -> Option<User> {
        if self.skipped.matches(&certificate.principal) {
            return None;
        }
        let user = self.user.as_ref();
        let names = user.map(|attribute| attribute.values(certificate));
        let name = names.and_then(|names| names.into_iter().next());
        let name = name.unwrap_or_else(|| certificate.principal.clone());
        let roles = self.roles.as_ref();
        let roles = roles.map(|attribute| attribute.values(certificate));
        (!name.is_empty()).then(|| User {
            name,
            backend_roles: roles.unwrap_or_default(),
            attributes: BTreeMap::new(),
            security_roles: Vec::new(),
        })
    }
}

impl Attribute {
    /// What the setting `text` asks for: `cn`, `dn:cn` or `san:email:*@example.com`. `None` if it is empty.
    fn new(text: &str) -> Result<Option<Self>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Ok(None);
        }
        let (source, rest) = text.split_once(':').unwrap_or(("dn", text));
        if source.eq_ignore_ascii_case("dn") {
            return Ok(Some(Self::Subject(rest.trim().to_owned())));
        }
        if !source.eq_ignore_ascii_case("san") {
            return Err(format!("[{text}] starts with neither dn: nor san:"));
        }
        let (kind, pattern) = rest.split_once(':').unwrap_or((rest, "*"));
        let kind = match kind.trim().to_ascii_lowercase().as_str() {
            "rfc822name" => Alternative::Email,
            "dnsname" => Alternative::Dns,
            "uniformresourceidentifier" => Alternative::Uri,
            "ipaddress" => Alternative::Ip,
            _ => {
                return Err(format!(
                    "[{text}] is not supported: use RFC822Name, DNSName, UniformResourceIdentifier or IPAddress"
                ));
            }
        };
        let pattern = match pattern.trim() {
            "" => "*",
            pattern if pattern.contains('?') || is_regex(pattern) => {
                return Err(format!("[{text}]: only * is supported in a pattern"));
            }
            pattern => pattern,
        };
        Ok(Some(Self::Alternative(
            kind,
            Pattern::new(&pattern.to_lowercase()),
        )))
    }

    /// What `certificate` says there, each value once.
    fn values(&self, certificate: &Certificate) -> Vec<String> {
        let mut values = Vec::new();
        let mut add = |value: &str| {
            if !values.iter().any(|known| known == value) {
                values.push(value.to_owned());
            }
        };
        match self {
            Self::Subject(kind) => certificate.subject(kind).for_each(&mut add),
            Self::Alternative(kind, pattern) => certificate
                .alternatives(*kind)
                .filter(|name| !name.is_empty() && pattern.matches(&name.to_lowercase()))
                .take(ALTERNATIVES)
                .for_each(&mut add),
        }
        values
    }
}

fn is_regex(pattern: &str) -> bool {
    pattern.starts_with('/') && pattern.ends_with('/')
}

#[cfg(test)]
mod tests;
