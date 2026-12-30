//! How a reader and the brokers trust each other: TLS, and signing in.

use std::fmt::{self, Debug, Formatter};

/// With neither, everybody on the way can read along.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Security {
    pub tls: Option<Tls>,
    pub sign_in: Option<SignIn>,
}

/// An encrypted connection to a broker whose certificate names its host.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Tls {
    /// The certificates that vouch for the brokers, as PEM. `None` for those that the system trusts.
    pub trusted: Option<String>,
    /// What the reader shows brokers that ask who it is.
    pub own: Option<Identity>,
}

/// The reader's own certificate.
#[derive(Clone, PartialEq, Eq)]
pub struct Identity {
    /// The certificate and those that vouch for it, as PEM.
    pub chain: String,
    /// Its private key, as PEM.
    pub key: String,
}

/// A user and the password, and how they are told.
#[derive(Clone, PartialEq, Eq)]
pub struct SignIn {
    pub mechanism: Mechanism,
    pub user: String,
    pub password: String,
}

/// The SASL mechanism of a sign-in.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mechanism {
    /// The password goes to the broker as it is.
    Plain,
    /// Both sides show that they know the password, and neither says it.
    ScramSha256,
    ScramSha512,
}

impl Mechanism {
    /// Its name between client and broker.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Plain => "PLAIN",
            Self::ScramSha256 => "SCRAM-SHA-256",
            Self::ScramSha512 => "SCRAM-SHA-512",
        }
    }
}

// Neither shows its secret, wherever it is printed.

impl Debug for Identity {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("Identity").finish_non_exhaustive()
    }
}

impl Debug for SignIn {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignIn")
            .field("mechanism", &self.mechanism)
            .field("user", &self.user)
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests;
