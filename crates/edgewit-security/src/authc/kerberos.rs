//! Users who sign in with a Kerberos ticket (`kerberos`).
//! <https://docs.opensearch.org/latest/security/authentication-backends/kerberos/>

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{kerberos::Name, user::User};

/// How the name in a ticket becomes that of a user.
#[derive(Debug, Clone)]
pub struct Kerberos {
    is_stripped: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default = "super::on")]
    strip_realm_from_principal: bool,
    /// Why a ticket is refused is logged at the level `debug`.
    #[serde(rename = "krb_debug")]
    _krb_debug: Option<Value>,
}

impl Kerberos {
    /// The domain that `config` describes.
    ///
    /// # Errors
    ///
    /// A setting that is unknown or cannot be used.
    pub fn new(config: Map<String, Value>) -> Result<Self, String> {
        let settings: Settings =
            serde_json::from_value(Value::Object(config)).map_err(|err| err.to_string())?;
        Ok(Self {
            is_stripped: settings.strip_realm_from_principal,
        })
    }

    /// The user `name`.
    #[must_use]
    pub fn user(&self, name: &Name) -> User {
        User {
            name: if self.is_stripped {
                name.local()
            } else {
                name.to_string()
            },
            backend_roles: Vec::new(),
            attributes: BTreeMap::new(),
            security_roles: Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests;
