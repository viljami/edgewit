//! A domain that signs in with JSON Web Tokens: where a request carries its token, and the keys and claims that make it
//! valid.

use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    jwt::{Claims, Key, Refusal, Token},
    user::User,
};

/// OpenSearch's `jwt_clock_skew_tolerance_seconds` when unset.
const SKEW: i64 = 30;

#[derive(Debug, Clone)]
pub struct Jwt {
    /// The header that carries the token, in lower case.
    pub header: String,
    /// The URL parameter that carries it when the header does not.
    pub parameter: Option<String>,
    keys: Vec<Key>,
    claims: Claims,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    signing_key: Option<OneOrMore>,
    jwt_header: Option<String>,
    jwt_url_parameter: Option<String>,
    jwt_clock_skew_tolerance_seconds: Option<i64>,
    subject_key: Option<OneOrMore>,
    roles_key: Option<OneOrMore>,
    required_audience: Option<OneOrMore>,
    required_issuer: Option<String>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum OneOrMore {
    One(String),
    More(Vec<String>),
}

impl OneOrMore {
    fn list(setting: Option<Self>) -> Vec<String> {
        match setting {
            None => Vec::new(),
            Some(Self::One(one)) => vec![one],
            Some(Self::More(more)) => more,
        }
    }
}

impl Jwt {
    /// The domain that `config` describes.
    ///
    /// # Errors
    ///
    /// A setting that is unknown or cannot be used, never with its value.
    pub fn new(config: Map<String, Value>) -> Result<Self, String> {
        let settings: Settings =
            serde_json::from_value(Value::Object(config)).map_err(|err| err.to_string())?;
        let keys = OneOrMore::list(settings.signing_key)
            .iter()
            .map(|key| Key::from_setting(key).map_err(|why| format!("a signing_key {why}")))
            .collect::<Result<Vec<_>, _>>()?;
        if keys.is_empty() {
            return Err("signing_key is missing".to_owned());
        }
        // OpenSearch takes a comma-separated list of audiences too.
        let audience = OneOrMore::list(settings.required_audience)
            .iter()
            .flat_map(|audience| audience.split(','))
            .map(|audience| audience.trim().to_owned())
            .filter(|audience| !audience.is_empty())
            .collect();
        Ok(Self {
            header: settings
                .jwt_header
                .unwrap_or_else(|| "authorization".to_owned())
                .to_ascii_lowercase(),
            parameter: settings.jwt_url_parameter.filter(|name| !name.is_empty()),
            keys,
            claims: Claims {
                subject: OneOrMore::list(settings.subject_key),
                roles: OneOrMore::list(settings.roles_key),
                audience,
                issuer: settings.required_issuer,
                skew: settings.jwt_clock_skew_tolerance_seconds.unwrap_or(SKEW),
            },
        })
    }

    /// The token of a request with the headers `header` reads and the URL query `query`. `Bearer` in front of it is
    /// optional, and the credentials of another scheme are no token.
    pub fn token<'a>(
        &self,
        header: impl Fn(&str) -> Option<&'a str>,
        query: Option<&'a str>,
    ) -> Option<&'a str> {
        if let Some(value) = header(&self.header) {
            return match value.trim().split_once(char::is_whitespace) {
                None => Some(value.trim()),
                Some((scheme, token)) if scheme.eq_ignore_ascii_case("bearer") => {
                    Some(token.trim())
                }
                Some(_) => None,
            };
        }
        let name = self.parameter.as_deref()?;
        query?
            .split('&')
            .filter_map(|pair| pair.split_once('='))
            .find(|(key, _)| *key == name)
            .map(|(_, token)| token)
    }

    /// The user that `token` signs in, `now` seconds after 1970.
    ///
    /// # Errors
    ///
    /// Why it does not.
    pub fn user(&self, token: &str, now: i64) -> Result<User, Refusal> {
        let token = Token::read(token)?;
        if !token.is_signed_by(&self.keys) {
            return Err(Refusal::Signature);
        }
        token.user(&self.claims, now)
    }
}

#[cfg(test)]
mod tests;
