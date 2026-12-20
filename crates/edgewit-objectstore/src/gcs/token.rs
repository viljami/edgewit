//! Google service account credentials (ADR 0071): an access token for Cloud Storage, from a JWT the service account's
//! RSA key signs (RS256), exchanged at the account's token URI and kept until shortly before it expires.
//! <https://developers.google.com/identity/protocols/oauth2/service-account#httprest>

use std::{
    fmt, io,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use base64::Engine as _;
use hyper::Method;
use ring::{rand::SystemRandom, signature};

use crate::{
    http::{self, ok},
    s3::sign::encode,
};

/// The OAuth scope of the tokens: read and write objects.
pub const SCOPE: &str = "https://www.googleapis.com/auth/devstorage.read_write";

/// Where tokens come from when the key file names no `token_uri`.
const TOKEN_URI: &str = "https://oauth2.googleapis.com/token";

/// How long before its expiry a token is renewed.
const MARGIN: Duration = Duration::from_secs(60);

/// A service account: its email, RSA key and token URI, with the token last obtained. Cloning shares the token.
/// `Debug` never shows the key.
#[derive(Clone)]
pub struct Credentials(Arc<Account>);

struct Account {
    email: String,
    key: signature::RsaKeyPair,
    token_uri: String,
    token: Mutex<Option<(String, Instant)>>,
}

impl fmt::Debug for Credentials {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Credentials")
            .field("client_email", &self.0.email)
            .field("token_uri", &self.0.token_uri)
            .finish_non_exhaustive()
    }
}

impl Credentials {
    /// The credentials of a service account key file (JSON, as Google issues it).
    ///
    /// # Errors
    ///
    /// The file is no JSON, lacks `client_email` or `private_key`, or the key is no PKCS #8 RSA key of 2048 bits or
    /// more.
    pub fn from_json(json: &[u8]) -> Result<Self, String> {
        let file: serde_json::Value = serde_json::from_slice(json)
            .map_err(|err| format!("not a service account key file: {err}"))?;
        let field = |name: &str| file.get(name).and_then(serde_json::Value::as_str);
        let email = field("client_email").ok_or("the key file has no client_email")?;
        let pem = field("private_key").ok_or("the key file has no private_key")?;
        let der: String = pem
            .lines()
            .filter(|line| !line.starts_with("-----"))
            .collect();
        let der = base64::engine::general_purpose::STANDARD
            .decode(der.trim())
            .map_err(|err| format!("the private_key is no PEM: {err}"))?;
        let key = signature::RsaKeyPair::from_pkcs8(&der)
            .map_err(|err| format!("the private_key is no usable RSA key: {err}"))?;
        Ok(Self(Arc::new(Account {
            email: email.to_owned(),
            key,
            token_uri: field("token_uri").unwrap_or(TOKEN_URI).to_owned(),
            token: Mutex::new(None),
        })))
    }

    /// A valid access token: the last one while it has more than a minute left, else a new one.
    ///
    /// # Errors
    ///
    /// The token URI cannot be reached or refuses the assertion.
    pub fn token(&self) -> io::Result<String> {
        let mut cached = self
            .0
            .token
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if let Some((token, until)) = cached.as_ref()
            && Instant::now() < *until
        {
            return Ok(token.clone());
        }
        let now = jiff::Timestamp::now().as_second();
        let body = format!(
            "grant_type={}&assertion={}",
            encode("urn:ietf:params:oauth:grant-type:jwt-bearer", true),
            self.assertion(now)?
        );
        let headers = [(
            "content-type".to_owned(),
            "application/x-www-form-urlencoded".to_owned(),
        )];
        let reply = ok(http::send(
            Method::POST,
            &self.0.token_uri,
            &headers,
            body.into_bytes(),
        )?)?;
        let answer: serde_json::Value =
            serde_json::from_slice(&reply.body).map_err(io::Error::other)?;
        let token = answer
            .get("access_token")
            .and_then(serde_json::Value::as_str)
            .ok_or_else(|| io::Error::other("the token URI answered no access_token"))?
            .to_owned();
        let lasts = answer
            .get("expires_in")
            .and_then(serde_json::Value::as_u64)
            .unwrap_or(3600);
        let until = Instant::now() + Duration::from_secs(lasts).saturating_sub(MARGIN);
        *cached = Some((token.clone(), until));
        Ok(token)
    }

    /// The signed JWT that asks for a token at the Unix time `now`, valid for an hour.
    ///
    /// # Errors
    ///
    /// Signing fails, which ring does only when the system has no randomness.
    pub fn assertion(&self, now: i64) -> io::Result<String> {
        let url = base64::engine::general_purpose::URL_SAFE_NO_PAD;
        let header = url.encode(br#"{"alg":"RS256","typ":"JWT"}"#);
        let claims = url.encode(
            serde_json::json!({
                "iss": self.0.email,
                "scope": SCOPE,
                "aud": self.0.token_uri,
                "iat": now,
                "exp": now + 3600,
            })
            .to_string(),
        );
        let signed = format!("{header}.{claims}");
        let mut signature = vec![0; self.0.key.public().modulus_len()];
        self.0
            .key
            .sign(
                &signature::RSA_PKCS1_SHA256,
                &SystemRandom::new(),
                signed.as_bytes(),
                &mut signature,
            )
            .map_err(|_| io::Error::other("the service account key could not sign"))?;
        Ok(format!("{signed}.{}", url.encode(signature)))
    }
}

#[cfg(test)]
mod tests;
