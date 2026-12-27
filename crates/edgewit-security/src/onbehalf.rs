//! Tokens on behalf of a user (ADR 0399): `POST /_plugins/_security/api/generateonbehalfoftoken` signs a JSON Web Token
//! that lets a service act as the caller for ten minutes at most. `config.dynamic.on_behalf_of` of `config.yml` has the
//! keys, which every node of a cluster shares, so each node takes the tokens of the others.
//! <https://docs.opensearch.org/latest/security/access-control/authentication-tokens/>

use base64::{Engine as _, engine::general_purpose::STANDARD};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, NONCE_LEN, Nonce, UnboundKey},
    hkdf,
    rand::{SecureRandom as _, SystemRandom},
};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{
    Subject,
    jwt::{self, Key},
    user::User,
};

/// The permission to ask for a token.
pub const CREATE: &str = "security:obo/create";

/// The answer without keys.
pub const DISABLED: &str = "The OnBehalfOf token generating API has been disabled, see {link to doc} for more \
                            information on this feature.";

/// The answer to one who signed in with a token.
pub const NO_TOKENS: &str = "Token-authenticated users cannot create new tokens";

/// The answer to one who wants to change a password with a token.
pub const NO_PASSWORDS: &str = "Token-authenticated users cannot change passwords";

/// How long a token lives if the request does not say so.
const DEFAULT_SECONDS: i64 = 300;
/// The longest a token lives, whatever the request says.
const MOST_SECONDS: i64 = 600;
/// Whom a token is for if the request does not say so.
const DEFAULT_SERVICE: &str = "self-issued";
/// What OpenSearch derives the key from beside `encryption_key`.
const DERIVED_FOR: &[u8] = b"opensearch-obo-jwt-encryption";
/// The claim with the roles, and the one with the encrypted roles.
const ROLES: [&str; 2] = ["roles", "encrypted_roles"];

/// `config.dynamic.on_behalf_of`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct File {
    #[serde(rename = "enabled")]
    _enabled: Value,
    signing_key: Option<String>,
    encryption_key: Option<String>,
}

/// The keys that sign tokens and hide the roles in them.
#[derive(Debug)]
pub struct Keys {
    signing: Key,
    roles: Option<LessSafeKey>,
}

/// A signed token.
#[derive(Debug, PartialEq, Eq)]
pub struct Issued {
    pub token: String,
    /// How long it lives.
    pub seconds: i64,
}

impl Keys {
    /// The keys in `section`, which turns the tokens on.
    ///
    /// # Errors
    ///
    /// An unknown setting, or a key that is missing, too short or not in Base64. The message never holds a key.
    pub fn new(section: Value) -> Result<Self, String> {
        let file: File = serde_json::from_value(section).map_err(|err| err.to_string())?;
        let key = |name: &str, text: &str| {
            let bytes = STANDARD.decode(text.trim());
            bytes.map_err(|_| format!("{name} is not in Base64"))
        };
        let signing = file.signing_key.ok_or("signing_key is missing")?;
        let signing = Key::hs512(key("signing_key", &signing)?)
            .ok_or("signing_key is too short: it needs 512 bits")?;
        let roles = match file.encryption_key {
            Some(text) => Some(derived(&key("encryption_key", &text)?)?),
            None => None,
        };
        Ok(Self { signing, roles })
    }

    /// The token that the request `body` of `subject` asks for, issued by the cluster `cluster` at `now`, in seconds after 1970.
    ///
    /// # Errors
    ///
    /// OpenSearch's message about what is wrong with `body`.
    pub fn issue(
        &self,
        body: &Value,
        subject: &Subject,
        cluster: &str,
        now: i64,
    ) -> Result<Issued, String> {
        let (service, seconds) = asked(body)?;
        let roles: Vec<&str> = subject.roles().iter().map(String::as_str).collect();
        let roles = roles.join(",");
        let [plain, hidden] = ROLES;
        let (claim, roles) = match &self.roles {
            Some(key) => (hidden, hide(key, &roles).ok_or("no random numbers")?),
            None => (plain, roles),
        };
        let claims = [
            ("sub", subject.user.name.as_str().into()),
            ("aud", service.into()),
            ("iss", cluster.into()),
            ("iat", now.into()),
            ("nbf", now.into()),
            ("exp", (now + seconds).into()),
            (claim, Value::String(roles)),
        ];
        let claims: Map<String, Value> = claims
            .into_iter()
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        let token = self
            .signing
            .token(&claims)
            .ok_or("no secret to sign with")?;
        Ok(Issued { token, seconds })
    }

    /// The user that `token` signs in at `now`; `None` unless the cluster `cluster` issued it with these keys. It has the
    /// roles that the token names, beside those that map its name now.
    #[must_use]
    pub fn user(&self, token: &str, cluster: &str, now: i64) -> Option<User> {
        let token = jwt::Token::read(token).ok()?;
        if !token.is_signed_by(std::slice::from_ref(&self.signing)) {
            return None;
        }
        let [plain, hidden] = ROLES.map(|name| token.text(name));
        let roles = match (hidden, plain) {
            (Some(hidden), _) => show(self.roles.as_ref()?, hidden)?,
            (None, plain) => plain?.to_owned(),
        };
        if !token.has("exp") || !token.has("aud") {
            return None;
        }
        let wanted = jwt::Claims {
            issuer: Some(cluster.to_owned()),
            ..jwt::Claims::default()
        };
        let mut user = token.user(&wanted, now).ok()?;
        let roles = roles.split(',').filter(|role| !role.is_empty());
        user.security_roles = roles.map(str::to_owned).collect();
        Some(user)
    }
}

/// The service and the seconds that `body` asks for.
fn asked(body: &Value) -> Result<(&str, i64), String> {
    let body = body.as_object().ok_or("The body must be an object")?;
    let names = ["durationSeconds", "description", "service"];
    if let Some(name) = body.keys().find(|name| !names.contains(&name.as_str())) {
        return Err(format!("Unrecognized parameter: {name}"));
    }
    let seconds = match body.get("durationSeconds") {
        None | Some(Value::Null) => Some(DEFAULT_SECONDS),
        Some(Value::String(text)) => text.parse().ok(),
        Some(value) => value.as_i64(),
    };
    let seconds = seconds.ok_or("durationSeconds must be a number.")?;
    let text = |name: &str| match body.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(text)) => Ok(Some(text.as_str())),
        Some(_) => Err(format!("{name} must be a text")),
    };
    text("description")?;
    let service = match text("service")? {
        None if body.contains_key("service") => "",
        service => service.unwrap_or(DEFAULT_SERVICE),
    };
    if service.is_empty() {
        return Err("Claims must be supplied with an audience value".to_owned());
    }
    if seconds <= 0 {
        return Err("The expiration time should be a positive integer".to_owned());
    }
    Ok((service, seconds.min(MOST_SECONDS)))
}

/// The AES key that OpenSearch derives from the bytes of `encryption_key`: with the second step of HKDF alone, so the
/// setting has to be as random as a key.
fn derived(secret: &[u8]) -> Result<LessSafeKey, String> {
    let unusable = |_| "encryption_key cannot be used".to_owned();
    let mut key = [0; 32];
    hkdf::Prk::new_less_safe(hkdf::HKDF_SHA256, secret)
        .expand(&[DERIVED_FOR], hkdf::HKDF_SHA256)
        .and_then(|derived| derived.fill(&mut key))
        .map_err(unusable)?;
    let key = UnboundKey::new(&AES_256_GCM, &key).map_err(unusable)?;
    Ok(LessSafeKey::new(key))
}

/// `roles` encrypted, behind the nonce of its own; `None` when the system has no random numbers.
fn hide(key: &LessSafeKey, roles: &str) -> Option<String> {
    let mut nonce = [0; NONCE_LEN];
    SystemRandom::new().fill(&mut nonce).ok()?;
    let mut hidden = roles.as_bytes().to_vec();
    let of_message = Nonce::assume_unique_for_key(nonce);
    key.seal_in_place_append_tag(of_message, Aad::empty(), &mut hidden)
        .ok()?;
    Some(STANDARD.encode([&nonce[..], &hidden].concat()))
}

/// The roles that [`hide`] wrote with the same `key`.
fn show(key: &LessSafeKey, hidden: &str) -> Option<String> {
    let mut hidden = STANDARD.decode(hidden).ok()?;
    let (nonce, roles) = hidden.split_at_mut_checked(NONCE_LEN)?;
    let nonce = Nonce::try_assume_unique_for_key(nonce).ok()?;
    let roles = key.open_in_place(nonce, Aad::empty(), roles).ok()?;
    String::from_utf8(roles.to_vec()).ok()
}

#[cfg(test)]
mod tests;
