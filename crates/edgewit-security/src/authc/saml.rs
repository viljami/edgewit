//! A domain whose users sign in at a SAML 2.0 identity provider (ADR 0193). The browser and `OpenSearch` Dashboards carry
//! the messages; this side writes the request, checks the answer, and gives a token of its own for it, which signs the
//! user in from then on. <https://docs.opensearch.org/latest/security/authentication-backends/saml/>

mod metadata;
mod request;
mod response;
mod settings;
mod time;
mod xml;

use std::collections::BTreeMap;

use ring::rand::{SecureRandom as _, SystemRandom};
use serde_json::{Map, Value, json};

pub use self::{
    metadata::Idp,
    settings::{Metadata, Source},
    xml::Refusal,
};
use self::{
    request::{Request, Signer},
    response::{Identity, Wanted},
};
use crate::{
    jwt::{self, Claims, Key, Token},
    user::User,
};

/// Where Dashboards takes the provider's answers, under its own address.
const ANSWERS: &str = "/_opendistro/_security/saml/acs";

/// How many seconds the clocks of two nodes may differ.
const SKEW: i64 = 30;

/// The claims that the plugin puts in its tokens beside the name and the roles: the name at the provider when another
/// attribute is the user's name, the kind of name, and the session there.
const NAME: &str = "saml_ni";
const FORMAT: &str = "saml_nif";
const SESSION: &str = "saml_si";

#[derive(Debug, Clone)]
pub struct Saml {
    pub metadata: Metadata,
    /// `sp.entity_id`.
    service: String,
    /// `kibana_url`, without a slash at the end.
    dashboards: String,
    /// The attributes with the user's name, the `NameID` when `None`, and with its backend roles.
    subject: Option<String>,
    roles: Option<String>,
    separator: Option<String>,
    /// Signs and checks this side's tokens.
    key: Key,
    claims: Claims,
    expiry: Expiry,
    signer: Option<Signer>,
    /// Whether users must always enter their password at the provider (`sp.forceAuthn`).
    again: bool,
}

/// When a token expires (`jwt.expiry`), in seconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Expiry {
    /// With the session at the provider, or after this time when the provider names no end.
    Auto(i64),
    /// This long after signing in.
    Now(i64),
    /// This long after the session ends.
    Session(i64),
}

impl Expiry {
    fn at(self, now: i64, ends: Option<i64>) -> Result<i64, String> {
        match self {
            Self::Auto(after) => Ok(ends.unwrap_or(now + after)),
            Self::Now(after) => Ok(now + after),
            Self::Session(after) => ends
                .map(|ends| ends + after)
                .ok_or("it has no SessionNotOnOrAfter, which jwt.expiry needs".to_owned()),
        }
    }
}

/// What a browser came back with.
#[derive(Debug, Clone, Copy)]
pub struct Answer<'a> {
    /// The document, out of its base64.
    pub text: &'a str,
    /// The request it answers.
    pub request: Option<&'a str>,
    /// Where the browser took it, when that is not the usual address.
    pub address: Option<&'a str>,
}

impl Saml {
    /// The 401 header that sends a user to `idp` with the request `id`, `now` seconds after 1970.
    #[must_use]
    pub fn challenge(&self, idp: &Idp, id: &str, now: i64) -> String {
        let request = Request {
            id,
            at: &time::write(now),
            to: &idp.sign_in,
            from: &self.service,
        };
        // Without a way to sign out there, signing in again would need no password.
        let again = self.again || idp.sign_out.is_none();
        let message = request.sign_in(&self.address(None), again);
        let address = request.address(&message, self.signer.as_ref());
        format!(
            r#"X-Security-IdP realm="OpenSearch Security" location="{address}" requestId="{id}""#
        )
    }

    /// A token for the user in the `answer` of `idp`.
    ///
    /// # Errors
    ///
    /// Why the answer does not count.
    pub fn exchange(&self, idp: &Idp, answer: Answer<'_>, now: i64) -> Result<String, Refusal> {
        let wanted = Wanted {
            issuer: &idp.entity_id,
            audience: &self.service,
            address: &self.address(answer.address),
            request: answer.request,
            now,
        };
        let identity = Identity::read(answer.text, &idp.keys, &wanted)?;
        let claims = self.claims_of(identity, now)?;
        let token = self.key.token(&claims);
        Ok(token.ok_or_else(|| "a public key signs no token".to_owned())?)
    }

    fn claims_of(&self, identity: Identity, now: i64) -> Result<Map<String, Value>, String> {
        let mut claims = Map::new();
        claims.insert("nbf".to_owned(), json!(now));
        claims.insert("exp".to_owned(), json!(self.expiry.at(now, identity.ends)?));
        let name = match &self.subject {
            Some(attribute) => {
                let own = identity.values(attribute).first().cloned();
                claims.insert(NAME.to_owned(), json!(identity.name));
                own.ok_or_else(|| format!("it has no attribute [{attribute}]"))?
            }
            None => identity.name.clone(),
        };
        claims.insert(self.claims.subject[0].clone(), json!(name));
        if let Some(attribute) = &self.roles {
            let mut roles: Vec<&str> = Vec::new();
            for value in identity.values(attribute) {
                match &self.separator {
                    Some(separator) => roles.extend(value.split(separator.as_str())),
                    None => roles.push(value),
                }
            }
            claims.insert(self.claims.roles[0].clone(), json!(roles));
        }
        if let Some(format) = identity.format {
            claims.insert(FORMAT.to_owned(), json!(short(&format)));
        }
        if let Some(session) = identity.session {
            claims.insert(SESSION.to_owned(), json!(session));
        }
        Ok(claims)
    }

    /// The user that a token of [`Self::exchange`] signs in.
    ///
    /// # Errors
    ///
    /// Why it does not.
    pub fn user(&self, token: &str, now: i64) -> Result<User, jwt::Refusal> {
        let token = Token::read(token)?;
        if !token.is_signed_by(std::slice::from_ref(&self.key)) {
            return Err(jwt::Refusal::Signature);
        }
        token.user(&self.claims, now)
    }

    /// Whether `user` may have come with a token of [`Self::exchange`].
    #[must_use]
    pub fn knows(&self, user: &User) -> bool {
        let claims = [NAME, FORMAT, SESSION];
        claims
            .iter()
            .any(|claim| user.attributes.contains_key(&format!("attr.jwt.{claim}")))
    }

    /// Where the user with these `attributes` signs out of `idp`, by the request `id`; `None` for a user who did not come
    /// from there, or a provider without such a place.
    #[must_use]
    pub fn sign_out(
        &self,
        idp: &Idp,
        attributes: &BTreeMap<String, String>,
        id: &str,
        now: i64,
    ) -> Option<String> {
        let claim = |name: &str| attributes.get(&format!("attr.jwt.{name}"));
        let request = Request {
            id,
            at: &time::write(now),
            to: idp.sign_out.as_deref()?,
            from: &self.service,
        };
        let name = claim(NAME).or_else(|| claim(&self.claims.subject[0]))?;
        let message = request.sign_out(name, claim(SESSION).map(String::as_str));
        Some(request.address(&message, self.signer.as_ref()))
    }

    /// Where the browser takes an answer: `address`, which may be a path of Dashboards, or the usual one.
    fn address(&self, address: Option<&str>) -> String {
        match address {
            Some(address) if address.starts_with('/') => format!("{}{address}", self.dashboards),
            Some(address) => address.to_owned(),
            None => format!("{}{ANSWERS}", self.dashboards),
        }
    }
}

/// A new id for a request. An XML ID starts with no digit.
#[must_use]
pub fn new_id() -> String {
    let mut random = [0; 16];
    // Only its being new counts; the clock would do for that, and the system's random numbers do not fail.
    let _ = SystemRandom::new().fill(&mut random);
    format!("_{:032x}", u128::from_be_bytes(random))
}

/// The plugin's short names of the kinds of names.
fn short(format: &str) -> &str {
    match format.rsplit(':').next().unwrap_or_default() {
        "unspecified" => "u",
        "emailAddress" => "email",
        "X509SubjectName" => "sn",
        "kerberos" => "ker",
        "entity" => "ent",
        "persistent" => "p",
        "transient" => "t",
        _ => format,
    }
}

#[cfg(test)]
mod tests;
