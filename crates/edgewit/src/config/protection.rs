//! What `security.*` keeps from users whatever their roles allow, and whom some may act as (ADR 0514).

use std::collections::BTreeMap;

use edgewit_core::java_regex::JavaRegex;
use edgewit_security::{password::Shape, protection::Protection};
use serde::Deserialize;

/// What a user is told whose new password does not fit, unless a message of its own is set.
const MISSHAPEN: &str = "Password does not match validation regex";

/// `security.protected_indices.*`: indices that only some roles change or read (`plugins.security.protected_indices.*`).
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ProtectedIndices {
    pub enabled: bool,
    pub indices: Vec<String>,
    pub roles: Vec<String>,
}

impl ProtectedIndices {
    /// They as the security crate takes them.
    #[must_use]
    pub fn protection(&self) -> Protection {
        if self.enabled {
            Protection::new(&self.indices, &self.roles)
        } else {
            Protection::default()
        }
    }
}

/// `security.authcz.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Authcz {
    /// `plugins.security.authcz.rest_impersonation_user`: by the name of a user, the users it may act as.
    pub rest_impersonation_user: BTreeMap<String, Vec<String>>,
}

/// What a password must look like that fits all of `pattern`, and what one is told whose password does not.
///
/// # Errors
///
/// Why `pattern` is no regular expression.
pub(super) fn shape(pattern: &str, message: Option<&str>) -> Result<Shape, String> {
    let pattern = JavaRegex::whole(pattern).map_err(|err| err.reason)?;
    Ok(Shape {
        fits: Box::new(move |password| pattern.matches(password)),
        message: message.unwrap_or(MISSHAPEN).to_owned(),
    })
}

#[cfg(test)]
mod tests;
