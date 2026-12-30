//! Signing in with PLAIN and SCRAM (RFC 5802), as the broker's side.

use std::{collections::BTreeMap, num::NonZeroU32};

use base64::{Engine, engine::general_purpose::STANDARD};
use kafka_protocol::{
    ResponseError,
    messages::{SaslAuthenticateResponse, SaslHandshakeResponse},
};
use ring::{digest, hmac, pbkdf2};

/// The passwords by user.
pub type Users = BTreeMap<String, String>;

const SALT: &[u8] = b"salt";
const TIMES: NonZeroU32 = NonZeroU32::new(4096).unwrap();

/// Where the sign-in of a connection is.
#[derive(Debug)]
pub struct SignIn {
    users: Users,
    mechanism: String,
    /// The client's and the broker's first message, once they are said.
    said: Option<(String, String)>,
    is_done: bool,
}

impl SignIn {
    pub fn new(users: Users) -> Self {
        Self {
            users,
            mechanism: String::new(),
            said: None,
            is_done: false,
        }
    }

    pub fn is_done(&self) -> bool {
        self.is_done
    }

    pub fn begin(&mut self, mechanism: &str) -> SaslHandshakeResponse {
        let known = ["PLAIN", "SCRAM-SHA-256", "SCRAM-SHA-512"];
        let is_known = known.contains(&mechanism);
        mechanism.clone_into(&mut self.mechanism);
        let unknown = ResponseError::UnsupportedSaslMechanism.code();
        SaslHandshakeResponse::default().with_error_code(if is_known { 0 } else { unknown })
    }

    pub fn hears(&mut self, message: &[u8]) -> SaslAuthenticateResponse {
        let message = String::from_utf8(message.to_vec()).expect("a text");
        let answer = SaslAuthenticateResponse::default();
        match self.answer(&message) {
            Some(said) => answer.with_auth_bytes(said.into()),
            None => answer
                .with_error_code(ResponseError::SaslAuthenticationFailed.code())
                .with_error_message(Some("Authentication failed".into())),
        }
    }

    /// The answer to `message`; `None` when the client may not come in.
    fn answer(&mut self, message: &str) -> Option<String> {
        if self.mechanism == "PLAIN" {
            let mut parts = message.split('\0').skip(1);
            let password = self.users.get(parts.next()?)?;
            self.is_done = parts.next() == Some(password);
            return self.is_done.then(String::new);
        }
        let Some((first, asked)) = &self.said else {
            let first = message.strip_prefix("n,,").expect("no channel");
            let nonce = field(first, "r");
            let salt = STANDARD.encode(SALT);
            let asked = format!("r={nonce}broker,s={salt},i={TIMES}");
            self.said = Some((first.to_owned(), asked.clone()));
            return Some(asked);
        };
        let user = field(first, "n").replace("=2C", ",").replace("=3D", "=");
        let password = self.users.get(&user)?;
        let (message, proof) = message.rsplit_once(",p=").expect("a proof");
        assert!(asked.starts_with(&format!("r={}", field(message, "r"))));
        let all = format!("{first},{asked},{message}");
        let signature = self.checks(password, &all, &STANDARD.decode(proof).expect("base64"))?;
        self.is_done = true;
        Some(format!("v={signature}"))
    }

    /// What the broker signs `all` with, if the `proof` comes from someone who knows `password`.
    fn checks(&self, password: &str, all: &str, proof: &[u8]) -> Option<String> {
        let (digest, hmac, pbkdf2) = if self.mechanism == "SCRAM-SHA-256" {
            (
                &digest::SHA256,
                hmac::HMAC_SHA256,
                pbkdf2::PBKDF2_HMAC_SHA256,
            )
        } else {
            (
                &digest::SHA512,
                hmac::HMAC_SHA512,
                pbkdf2::PBKDF2_HMAC_SHA512,
            )
        };
        let mut salted = vec![0; digest.output_len()];
        pbkdf2::derive(pbkdf2, TIMES, SALT, password.as_bytes(), &mut salted);
        let sign = |key: &[u8], what: &str| hmac::sign(&hmac::Key::new(hmac, key), what.as_bytes());
        let stored = digest::digest(digest, sign(&salted, "Client Key").as_ref());
        let signature = sign(stored.as_ref(), all);
        let both = proof.iter().zip(signature.as_ref());
        let key: Vec<u8> = both.map(|(proof, signature)| proof ^ signature).collect();
        let server = sign(&salted, "Server Key");
        (digest::digest(digest, &key).as_ref() == stored.as_ref())
            .then(|| STANDARD.encode(sign(server.as_ref(), all)))
    }
}

/// The field `letter` of a message.
fn field<'a>(message: &'a str, letter: &str) -> &'a str {
    let mut fields = message.split(',');
    let found = fields.find_map(|field| field.strip_prefix(letter)?.strip_prefix('='));
    found.expect("the field")
}
