//! Password hashes and the password policy. Hashes are bcrypt, as OpenSearch's `hash.sh` writes them (`$2y$12$…`;
//! `$2a$` and `$2b$` read too). New passwords are hashed with 12 rounds, OpenSearch's default, and checked as the
//! security REST API checks them: an optional minimum length, at most 100 characters, and a `zxcvbn` score
//! (default `strong`) that also refuses a password like the user name.

use std::{fmt, sync::LazyLock};

use serde::Deserialize;

/// bcrypt rounds for new hashes: `plugins.security.password.hashing.bcrypt.rounds`'s default.
pub const ROUNDS: u32 = 12;

/// OpenSearch's longest accepted password.
const MAX_LENGTH: usize = 100;

/// A hash every unknown user is checked against, so a wrong user name takes as long as a wrong password. It is the
/// hash of 32 random bytes, made on first use and never kept.
static DECOY: LazyLock<String> = LazyLock::new(|| {
    let mut secret = [0_u8; 32];
    let _ = ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut secret);
    let secret: String = secret
        .iter()
        .map(|byte| char::from(b'a' + byte % 26))
        .collect();
    hash(&secret).unwrap_or_default()
});

/// A password that nobody can guess: 32 letters and digits, about 190 bits.
#[must_use]
pub fn random() -> String {
    let mut password = String::new();
    while password.len() < 32 {
        let mut byte = [0_u8];
        // Without random numbers there is no safe password to give.
        if ring::rand::SecureRandom::fill(&ring::rand::SystemRandom::new(), &mut byte).is_ok() {
            password.extend(sign(byte[0]));
        }
    }
    password
}

/// The letter or digit for a random `byte`; `None` for the last eight, which would make some of them more likely.
fn sign(byte: u8) -> Option<char> {
    const SIGNS: &[u8; 62] = b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    (byte < 248).then(|| char::from(SIGNS[usize::from(byte % 62)]))
}

/// Whether `hash` is a bcrypt hash this crate can check.
#[must_use]
pub fn is_supported(hash: &str) -> bool {
    hash.len() == 60 && ["$2a$", "$2b$", "$2y$"].iter().any(|v| hash.starts_with(v))
}

/// Whether `password` matches `hash`. A malformed hash matches nothing.
#[must_use]
pub fn verify(password: &str, hash: &str) -> bool {
    bcrypt::verify(password, hash).unwrap_or(false)
}

/// Spends the time of a [`verify`] without a user: for user names that do not exist.
pub fn verify_decoy(password: &str) {
    let _ = verify(password, &DECOY);
}

/// A new bcrypt hash of `password` with [`ROUNDS`].
///
/// # Errors
///
/// Only when the system's random source fails.
pub fn hash(password: &str) -> Result<String, String> {
    bcrypt::hash(password, ROUNDS).map_err(|err| format!("cannot hash the password: {err}"))
}

/// The score a new password must reach: `plugins.security.restapi.password_score_based_validation_strength`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strength {
    Fair,
    Good,
    #[default]
    Strong,
    VeryStrong,
}

impl Strength {
    fn score(self) -> u8 {
        match self {
            Self::Fair => 1,
            Self::Good => 2,
            Self::Strong => 3,
            Self::VeryStrong => 4,
        }
    }
}

/// What new passwords must meet.
#[derive(Debug, Clone, Copy, Default)]
pub struct Policy {
    /// `plugins.security.restapi.password_min_length`: none by default, as in OpenSearch.
    pub min_length: Option<usize>,
    pub strength: Strength,
    /// What it must look like; read once, when the node starts.
    pub shape: Option<&'static Shape>,
}

/// What a password must look like: `plugins.security.restapi.password_validation_regex`.
pub struct Shape {
    /// Whether all of a password fits the expression.
    pub fits: Box<dyn Fn(&str) -> bool + Send + Sync>,
    /// `plugins.security.restapi.password_validation_error_message`: what one is told whose password does not.
    pub message: String,
}

impl fmt::Debug for Shape {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Shape").field(&self.message).finish()
    }
}

/// Why a new password is refused: the REST API's `reason`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    TooShort,
    TooLong,
    /// Its message is the administrator's.
    Misshapen(&'static str),
    Weak,
    SimilarToUserName,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::TooShort => "Password is too short",
            Self::TooLong => "Password is too long",
            Self::Misshapen(message) => message,
            Self::Weak => "Weak password",
            Self::SimilarToUserName => "Password is similar to user name",
        })
    }
}

impl Policy {
    /// Checks the new `password` of `user`, in OpenSearch's order: length, then shape, then score, then likeness to
    /// the name.
    ///
    /// # Errors
    ///
    /// The first rule the password breaks.
    pub fn check(&self, user: &str, password: &str) -> Result<(), Refusal> {
        let length = password.chars().count();
        if length == 0 || self.min_length.is_some_and(|min| length < min) {
            return Err(Refusal::TooShort);
        }
        if length > MAX_LENGTH {
            return Err(Refusal::TooLong);
        }
        if let Some(shape) = self.shape.filter(|shape| !(shape.fits)(password)) {
            return Err(Refusal::Misshapen(&shape.message));
        }
        let entropy = zxcvbn::zxcvbn(password, &[user]);
        if u8::from(entropy.score()) < self.strength.score() {
            return Err(Refusal::Weak);
        }
        // zxcvbn finds the user name as a dictionary word, as OpenSearch's check of the user-input dictionary does.
        let name = user.to_lowercase();
        let similar = entropy.sequence().iter().any(|part| {
            matches!(&part.pattern, zxcvbn::matching::patterns::MatchPattern::Dictionary(dict)
                if dict.matched_word == name)
        });
        if similar {
            return Err(Refusal::SimilarToUserName);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
