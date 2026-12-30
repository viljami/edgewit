//! SCRAM: how a client and a broker show each other that they know a password (RFC 5802, RFC 7677).

use std::{collections::BTreeMap, num::NonZeroU32};

use base64::{Engine, engine::general_purpose::STANDARD};
use ring::{
    digest, hmac, pbkdf2,
    rand::{SecureRandom, SystemRandom},
};

use crate::{Error, security::Mechanism};

/// The client binds the sign-in to no channel: `n,,` in base64.
const NO_CHANNEL: &str = "biws";

/// How often the password is hashed at least; below it a listener could guess the password.
const FEWEST: u32 = 4096;
/// More would keep a processor busy for whoever answers. Kafka takes 16384 at most.
const MOST: u32 = 100_000;

/// What one of the two mechanisms hashes with.
struct Hashes {
    digest: &'static digest::Algorithm,
    hmac: hmac::Algorithm,
    pbkdf2: pbkdf2::Algorithm,
}

/// A sign-in that has begun.
pub struct Client {
    hashes: Hashes,
    nonce: String,
    /// The first message without its header.
    first: String,
}

/// The answer to the broker's first message.
pub struct Proof {
    /// What the broker gets.
    pub message: String,
    /// What a broker that knows the password signs, and with what.
    signed: (hmac::Key, String),
}

impl Client {
    /// Begins a sign-in of `user`. `None` for a mechanism that is not SCRAM.
    pub fn new(mechanism: Mechanism, user: &str) -> Result<Option<Self>, Error> {
        let mut nonce = [0; 24];
        let filled = SystemRandom::new().fill(&mut nonce);
        filled.map_err(|_| Error::failed("the system has no random numbers"))?;
        Ok(Self::with(mechanism, user, STANDARD.encode(nonce)))
    }

    fn with(mechanism: Mechanism, user: &str, nonce: String) -> Option<Self> {
        let hashes = match mechanism {
            Mechanism::Plain => return None,
            Mechanism::ScramSha256 => Hashes {
                digest: &digest::SHA256,
                hmac: hmac::HMAC_SHA256,
                pbkdf2: pbkdf2::PBKDF2_HMAC_SHA256,
            },
            Mechanism::ScramSha512 => Hashes {
                digest: &digest::SHA512,
                hmac: hmac::HMAC_SHA512,
                pbkdf2: pbkdf2::PBKDF2_HMAC_SHA512,
            },
        };
        let user = user.replace('=', "=3D").replace(',', "=2C");
        Some(Self {
            hashes,
            first: format!("n={user},r={nonce}"),
            nonce,
        })
    }

    /// The first message to the broker.
    pub fn first(&self) -> String {
        format!("n,,{}", self.first)
    }

    /// Answers the broker's first message with a proof of knowing `password`.
    pub fn prove(&self, password: &str, asked: &[u8]) -> Result<Proof, Error> {
        let asked = text(asked)?;
        let fields = fields(asked);
        let nonce = fields.get("r").filter(|nonce| {
            let theirs = nonce.strip_prefix(&*self.nonce);
            theirs.is_some_and(|theirs| !theirs.is_empty())
        });
        let salt = fields.get("s").and_then(|salt| STANDARD.decode(salt).ok());
        let times = fields.get("i").and_then(|times| times.parse().ok());
        let times = times.filter(|times| (FEWEST..=MOST).contains(times));
        let (Some(nonce), Some(salt), Some(times)) = (nonce, salt, times.and_then(NonZeroU32::new))
        else {
            return Err(wrong());
        };
        let Hashes {
            digest,
            hmac,
            pbkdf2,
        } = self.hashes;
        let mut salted = vec![0; digest.output_len()];
        pbkdf2::derive(pbkdf2, times, &salt, password.as_bytes(), &mut salted);
        let sign = |key: &[u8], what: &str| hmac::sign(&hmac::Key::new(hmac, key), what.as_bytes());
        let message = format!("c={NO_CHANNEL},r={nonce}");
        let all = format!("{},{asked},{message}", self.first);

        let client = sign(&salted, "Client Key");
        let stored = digest::digest(digest, client.as_ref());
        let signature = sign(stored.as_ref(), &all);
        let both = client.as_ref().iter().zip(signature.as_ref());
        let proof: Vec<u8> = both.map(|(key, signature)| key ^ signature).collect();
        let server = sign(&salted, "Server Key");
        Ok(Proof {
            message: format!("{message},p={}", STANDARD.encode(proof)),
            signed: (hmac::Key::new(hmac, server.as_ref()), all),
        })
    }
}

impl Proof {
    /// Checks that the broker knows the password too.
    pub fn check(&self, answer: &[u8]) -> Result<(), Error> {
        let fields = fields(text(answer)?);
        let theirs = fields.get("v").and_then(|v| STANDARD.decode(v).ok());
        let (key, signed) = &self.signed;
        let theirs = theirs.ok_or_else(wrong)?;
        hmac::verify(key, signed.as_bytes(), &theirs).map_err(|_| wrong())
    }
}

fn text(message: &[u8]) -> Result<&str, Error> {
    std::str::from_utf8(message).map_err(|_| wrong())
}

/// The fields of a message by their letters.
fn fields(message: &str) -> BTreeMap<&str, &str> {
    let fields = message.split(',');
    fields.filter_map(|field| field.split_once('=')).collect()
}

fn wrong() -> Error {
    Error::failed("the broker's part of the sign-in is wrong")
}

#[cfg(test)]
mod tests;
