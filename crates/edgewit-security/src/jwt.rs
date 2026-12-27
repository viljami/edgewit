//! Signing in with a JSON Web Token (RFC 7519), as the security plugin's `jwt` HTTP authenticator does: the token's
//! signature, times, audience and issuer are checked, and its claims name the user and its backend roles.
//! <https://docs.opensearch.org/latest/security/authentication-backends/jwt/>

pub mod key;

use std::{collections::BTreeMap, fmt};

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use serde_json::{Map, Value};

pub use self::key::Key;
use crate::user::User;

/// Which claims a token must have, and which name the user.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Claims {
    /// `subject_key`: the path of the claim with the user's name; `sub` when empty.
    pub subject: Vec<String>,
    /// `roles_key`: the path of the claim with the backend roles; none when empty.
    pub roles: Vec<String>,
    /// `required_audience`: one of these must be in `aud`; any or none will do when empty.
    pub audience: Vec<String>,
    /// `required_issuer`.
    pub issuer: Option<String>,
    /// How many seconds the clocks of the issuer and this node may differ.
    pub skew: i64,
}

/// Why a token does not sign in. It never holds the token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    Malformed,
    Signature,
    Expired,
    NotYetValid,
    Audience,
    Issuer,
    NoSubject,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "it is not a JSON Web Token",
            Self::Signature => "no key of the configuration signed it",
            Self::Expired => "it has expired",
            Self::NotYetValid => "it is not valid yet",
            Self::Audience => "its audience (aud) is not required_audience",
            Self::Issuer => "its issuer (iss) is not required_issuer",
            Self::NoSubject => "the claim with the user's name is missing or empty",
        })
    }
}

/// The token in the header `value`. `Bearer` in front of it is optional, and the credentials of another scheme are none.
#[must_use]
pub fn bearer(value: &str) -> Option<&str> {
    match value.trim().split_once(char::is_whitespace) {
        None => Some(value.trim()),
        Some((scheme, token)) => scheme
            .eq_ignore_ascii_case("bearer")
            .then_some(token.trim()),
    }
}

/// A token taken apart, its signature not checked yet.
#[derive(Debug)]
pub struct Token<'a> {
    algorithm: String,
    /// The id of the key that signed it, if it says so.
    pub key_id: Option<String>,
    signed: &'a str,
    signature: Vec<u8>,
    claims: Map<String, Value>,
}

impl<'a> Token<'a> {
    /// Takes `token` apart.
    ///
    /// # Errors
    ///
    /// [`Refusal::Malformed`].
    pub fn read(token: &'a str) -> Result<Self, Refusal> {
        let (signed, signature) = token.rsplit_once('.').ok_or(Refusal::Malformed)?;
        let (header, claims) = signed.split_once('.').ok_or(Refusal::Malformed)?;
        let object = |part: &str| {
            let bytes = URL_SAFE_NO_PAD.decode(part).ok()?;
            serde_json::from_slice::<Map<String, Value>>(&bytes).ok()
        };
        let header = object(header).ok_or(Refusal::Malformed)?;
        // RFC 7515 §4.1.11: extensions the token calls critical must be understood, and none is here.
        if header.contains_key("crit") {
            return Err(Refusal::Malformed);
        }
        let text = |name: &str| header.get(name).and_then(Value::as_str).map(str::to_owned);
        Ok(Self {
            algorithm: text("alg").ok_or(Refusal::Malformed)?,
            key_id: text("kid"),
            signed,
            signature: URL_SAFE_NO_PAD
                .decode(signature)
                .map_err(|_| Refusal::Malformed)?,
            claims: object(claims).ok_or(Refusal::Malformed)?,
        })
    }

    /// Whether one of `keys` signed the token.
    #[must_use]
    pub fn is_signed_by(&self, keys: &[Key]) -> bool {
        keys.iter()
            .any(|key| key.verifies(&self.algorithm, self.signed.as_bytes(), &self.signature))
    }

    /// The user the token names, `now` seconds after 1970. Its signature must have been checked.
    ///
    /// # Errors
    ///
    /// Which of the `wanted` claims it lacks.
    pub fn user(&self, wanted: &Claims, now: i64) -> Result<User, Refusal> {
        let time = |name: &str| self.claims.get(name).map(seconds);
        // A time that cannot be read counts as one that does not hold.
        if time("exp").is_some_and(|at| at.is_none_or(|at| at.saturating_add(wanted.skew) <= now)) {
            return Err(Refusal::Expired);
        }
        if time("nbf").is_some_and(|at| at.is_none_or(|at| at.saturating_sub(wanted.skew) > now)) {
            return Err(Refusal::NotYetValid);
        }
        let audience = self.claims.get("aud").map(strings).unwrap_or_default();
        if !wanted.audience.is_empty() && !wanted.audience.iter().any(|one| audience.contains(one))
        {
            return Err(Refusal::Audience);
        }
        let issuer = self.claims.get("iss").and_then(Value::as_str);
        if wanted.issuer.is_some() && wanted.issuer.as_deref() != issuer {
            return Err(Refusal::Issuer);
        }
        let name = if wanted.subject.is_empty() {
            self.claims
                .get("sub")
                .and_then(Value::as_str)
                .map(str::to_owned)
        } else {
            self.claim(&wanted.subject).and_then(scalar)
        };
        let name = name
            .map(|name| name.trim().to_owned())
            .filter(|name| !name.is_empty())
            .ok_or(Refusal::NoSubject)?;
        let roles = match self.claim(&wanted.roles) {
            Some(Value::String(roles)) => roles.split(',').map(str::to_owned).collect(),
            Some(roles) => strings(roles),
            None => Vec::new(),
        };
        let mut backend_roles: Vec<String> = Vec::new();
        for role in roles.iter().map(|role| role.trim()) {
            if !role.is_empty() && !backend_roles.iter().any(|known| known == role) {
                backend_roles.push(role.to_owned());
            }
        }
        let mut attributes = BTreeMap::new();
        for (name, value) in &self.claims {
            flatten(&format!("attr.jwt.{name}"), value, &mut attributes);
        }
        Ok(User {
            name,
            backend_roles,
            attributes,
            security_roles: Vec::new(),
        })
    }

    /// Whether it has the claim `name`.
    pub(crate) fn has(&self, name: &str) -> bool {
        self.claims.contains_key(name)
    }

    /// The claim `name`, if it is a text.
    pub(crate) fn text(&self, name: &str) -> Option<&str> {
        self.claims.get(name)?.as_str()
    }

    /// The claim at `path`; `None` for an empty path.
    fn claim(&self, path: &[String]) -> Option<&Value> {
        let (first, rest) = path.split_first()?;
        rest.iter()
            .try_fold(self.claims.get(first)?, |value, name| value.get(name))
    }
}

/// The whole seconds of a time claim, which may have a fraction (RFC 7519 §2).
fn seconds(value: &Value) -> Option<i64> {
    let Value::Number(number) = value else {
        return None;
    };
    let text = number.to_string();
    text.split('.').next()?.parse().ok()
}

/// A claim's value as text; `None` for a list, an object and null, which are no name.
fn scalar(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(_) | Value::Bool(_) => Some(value.to_string()),
        Value::Null | Value::Array(_) | Value::Object(_) => None,
    }
}

/// The texts of a claim that holds one or a list of them.
fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::Array(values) => values.iter().filter_map(scalar).collect(),
        other => scalar(other).into_iter().collect(),
    }
}

/// Puts `value` in `into` as the attribute `name`, an object as one attribute for each of its values
/// (`attr.jwt.address.city`).
fn flatten(name: &str, value: &Value, into: &mut BTreeMap<String, String>) {
    match value {
        Value::Object(values) => {
            for (key, value) in values {
                flatten(&format!("{name}.{key}"), value, into);
            }
        }
        Value::Null => {}
        other => {
            let text = scalar(other).unwrap_or_else(|| other.to_string());
            into.insert(name.to_owned(), text);
        }
    }
}

#[cfg(test)]
mod tests;
