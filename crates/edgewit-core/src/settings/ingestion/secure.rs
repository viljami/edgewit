//! How an index and the brokers of its stream trust each other: `security.protocol`, `ssl.*` and `sasl.*` of Kafka's
//! client.
//! <https://kafka.apache.org/documentation/#security>

use super::Ingestion;

const PROTOCOL: &str = "security.protocol";
const MECHANISM: &str = "sasl.mechanism";
const JAAS: &str = "sasl.jaas.config";
const TRUSTED: &str = "ssl.truststore.certificates";
const CHAIN: &str = "ssl.keystore.certificate.chain";
const KEY: &str = "ssl.keystore.key";
/// The secret of a user of AWS.
const SECRET_KEY: &str = "secret_key";

/// The parameters that nobody is shown.
pub const SECRETS: [&str; 3] = [JAAS, KEY, SECRET_KEY];

/// The mechanisms, and the class that reads the user and the password of each.
const MECHANISMS: [(&str, &str); 3] = [
    ("PLAIN", PLAIN_MODULE),
    ("SCRAM-SHA-256", SCRAM_MODULE),
    ("SCRAM-SHA-512", SCRAM_MODULE),
];
const PLAIN_MODULE: &str = "org.apache.kafka.common.security.plain.PlainLoginModule";
const SCRAM_MODULE: &str = "org.apache.kafka.common.security.scram.ScramLoginModule";

/// What a connection to a broker is to be.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Secure<'a> {
    pub tls: Option<Tls<'a>>,
    pub sign_in: Option<SignIn<'a>>,
}

/// Certificates, each as PEM.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Tls<'a> {
    /// Those that vouch for the brokers. `None` for the system's.
    pub trusted: Option<&'a str>,
    /// The index's own certificate with those that vouch for it, and its private key.
    pub own: Option<(&'a str, &'a str)>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct SignIn<'a> {
    /// The name of the SASL mechanism.
    pub mechanism: &'a str,
    pub user: String,
    pub password: String,
}

impl Ingestion {
    /// How to connect to the brokers.
    ///
    /// # Errors
    ///
    /// Why the parameters do not go together. It names no secret.
    pub fn secure(&self) -> Result<Secure<'_>, String> {
        let protocol = self.param(PROTOCOL).unwrap_or("PLAINTEXT").to_uppercase();
        let (tls, sign_in) = match protocol.as_str() {
            "SSL" => (true, false),
            "SASL_SSL" => (true, true),
            "SASL_PLAINTEXT" => (false, true),
            _ => (false, false),
        };
        Ok(Secure {
            tls: tls.then(|| self.tls()).transpose()?,
            sign_in: sign_in.then(|| self.sign_in()).transpose()?,
        })
    }

    /// Whether [`Self::secure`] fails for want of a secret.
    pub(super) fn lacks_secret(&self) -> bool {
        let lacks =
            |secret: &str, with: &str| self.param(with).is_some() && self.param(secret).is_none();
        lacks(JAAS, MECHANISM) || lacks(KEY, CHAIN)
    }

    fn tls(&self) -> Result<Tls<'_>, String> {
        let own = match (self.param(CHAIN), self.param(KEY)) {
            (Some(chain), Some(key)) => Some((chain, key)),
            (None, None) => None,
            _ => return Err(format!("[{CHAIN}] and [{KEY}] go together")),
        };
        Ok(Tls {
            trusted: self.param(TRUSTED),
            own,
        })
    }

    fn sign_in(&self) -> Result<SignIn<'_>, String> {
        let needed = |name| {
            let given = self.param(name);
            given.ok_or_else(|| format!("[{PROTOCOL}] with SASL needs [{name}]"))
        };
        let mechanism = needed(MECHANISM)?;
        let login = needed(JAAS)?;
        let mut known = MECHANISMS.iter();
        let known = known.find(|(name, _)| *name == mechanism);
        let login = known.and_then(|(_, module)| Login::read(login, module));
        let Login { user, password } = login
            .ok_or_else(|| format!("[{JAAS}] does not have the login module of [{mechanism}]"))?;
        Ok(SignIn {
            mechanism,
            user,
            password,
        })
    }
}

/// Whether Edgewit can connect as this `param` says. What it does not know could keep a stream safe, so it is refused.
pub(super) fn is_supported(param: &str, value: &str) -> bool {
    let is_one = |of: &[&str]| of.iter().any(|one| one.eq_ignore_ascii_case(value));
    match param {
        PROTOCOL => is_one(&["PLAINTEXT", "SSL", "SASL_PLAINTEXT", "SASL_SSL"]),
        MECHANISM => MECHANISMS.iter().any(|(name, _)| *name == value),
        JAAS => [PLAIN_MODULE, SCRAM_MODULE]
            .iter()
            .any(|module| Login::read(value, module).is_some()),
        "ssl.truststore.type" | "ssl.keystore.type" => value == "PEM",
        "ssl.endpoint.identification.algorithm" => is_one(&["https"]),
        "isolation.level" => is_one(&["read_uncommitted", "read_committed"]),
        TRUSTED | CHAIN | KEY => value.contains("-----BEGIN "),
        _ => !["sasl.", "ssl.", "security.", "interceptor."]
            .iter()
            .any(|kind| param.starts_with(kind)),
    }
}

/// A user and the password.
struct Login {
    user: String,
    password: String,
}

impl Login {
    /// Reads `<module> required username="…" password="…";`, Java's way to say them.
    fn read(text: &str, module: &str) -> Option<Self> {
        let rest = text.trim().strip_suffix(';')?.strip_prefix(module)?;
        let rest = rest.strip_prefix(char::is_whitespace)?.trim_start();
        let mut rest = rest.strip_prefix("required")?;
        let (mut user, mut password) = (None, None);
        while !rest.trim_start().is_empty() {
            let (name, value) = rest.strip_prefix(char::is_whitespace)?.split_once('=')?;
            let (value, after) = quoted(value)?;
            let said = match name.trim() {
                "username" => &mut user,
                "password" => &mut password,
                _ => return None,
            };
            *said = Some(value);
            rest = after;
        }
        Some(Self {
            user: user?,
            password: password?,
        })
    }
}

/// The text in quotes that `text` begins with, and what comes after it.
fn quoted(text: &str) -> Option<(String, &str)> {
    let text = text.trim_start();
    let quote = text.chars().next().filter(|c| ['"', '\''].contains(c))?;
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1);
    while let Some((at, c)) = chars.next() {
        match c {
            '\\' => value.push(chars.next()?.1),
            c if c == quote => return Some((value, &text[at + quote.len_utf8()..])),
            c => value.push(c),
        }
    }
    None
}

#[cfg(test)]
mod tests;
