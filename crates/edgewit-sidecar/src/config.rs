//! The sidecar's configuration, from environment variables only (ADR 0030): a sidecar runs in a container next to
//! Edgewit. A secret is read from `NAME`, or from the file named by `NAME_FILE`, never from a command line.

use std::time::Duration;

/// Looks up one environment variable. `std::env::var` in the binary, a map in the tests.
pub type Env<'a> = &'a dyn Fn(&str) -> Option<String>;

/// Where documents go and how they are batched.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sink {
    /// `http://host:port`, without a trailing slash.
    pub url: String,
    pub index: String,
    /// Sent as HTTP Basic when set: an internal user of Edgewit's security, as in OpenSearch.
    pub credentials: Option<Credentials>,
    pub batch: Batch,
}

/// An Edgewit internal user.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}

/// How many messages one `_bulk` request carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Batch {
    /// At most this many messages.
    pub docs: usize,
    /// At most this many bytes of documents (a single larger message is sent alone).
    pub bytes: usize,
    /// How long to wait for a batch to fill before sending what arrived.
    pub wait: Duration,
}

/// The NATS `JetStream` source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Nats {
    pub url: String,
    pub stream: String,
    /// The durable pull consumer, created when it does not exist.
    pub consumer: String,
    pub filter_subject: Option<String>,
}

/// The Apache Iggy source.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Iggy {
    /// The server's TCP address, `host:port`.
    pub address: String,
    pub username: String,
    pub password: String,
    pub stream: String,
    pub topic: String,
    /// The consumer whose offsets the Iggy server keeps, per partition.
    pub consumer: String,
}

/// `_bulk` takes 1000 operations or 4 MiB per batch (ADR 0007); the defaults stay below both.
const MAX_DOCS: usize = 1000;
const MAX_BYTES: usize = 4 << 20;

impl Sink {
    /// # Errors
    ///
    /// A required variable is missing, or a value is out of range or does not parse.
    pub fn from_env(env: Env<'_>) -> Result<Self, String> {
        let url = env("EDGEWIT_URL").unwrap_or_else(|| "http://127.0.0.1:9200".to_owned());
        let url = url.trim_end_matches('/').to_owned();
        if url.starts_with("https://") {
            return Err(format!(
                "EDGEWIT_URL: {url}: HTTPS is not supported by the sidecar yet; reach Edgewit over http://"
            ));
        }
        let authority = url.strip_prefix("http://").unwrap_or_default();
        if authority.is_empty() || authority.contains('/') {
            return Err(format!(
                "EDGEWIT_URL: {url}: expected http://host:port without a path"
            ));
        }
        for removed in ["EDGEWIT_AUTH_TOKEN", "EDGEWIT_AUTH_TOKEN_FILE"] {
            if env(removed).is_some() {
                return Err(format!(
                    "{removed} is no longer supported: Edgewit 3.0 removed the token; set EDGEWIT_USERNAME and \
                     EDGEWIT_PASSWORD (or EDGEWIT_PASSWORD_FILE) to an internal user"
                ));
            }
        }
        let credentials = secret(env, "EDGEWIT_PASSWORD")?.map(|password| Credentials {
            username: env("EDGEWIT_USERNAME").unwrap_or_else(|| "admin".to_owned()),
            password,
        });
        Ok(Self {
            url,
            index: required(env, "EDGEWIT_INDEX")?,
            credentials,
            batch: Batch {
                docs: number(env, "SIDECAR_BATCH_DOCS", 500, 1, MAX_DOCS)?,
                bytes: number(env, "SIDECAR_BATCH_BYTES", MAX_BYTES, 1, MAX_BYTES)?,
                wait: Duration::from_millis(
                    number(env, "SIDECAR_BATCH_WAIT_MS", 500, 1, 60_000)?
                        .try_into()
                        .unwrap_or(u64::MAX),
                ),
            },
        })
    }
}

impl Nats {
    /// # Errors
    ///
    /// `NATS_STREAM` is missing.
    pub fn from_env(env: Env<'_>) -> Result<Self, String> {
        Ok(Self {
            url: env("NATS_URL").unwrap_or_else(|| "nats://127.0.0.1:4222".to_owned()),
            stream: required(env, "NATS_STREAM")?,
            consumer: env("NATS_CONSUMER").unwrap_or_else(|| "edgewit".to_owned()),
            filter_subject: env("NATS_FILTER_SUBJECT"),
        })
    }
}

impl Iggy {
    /// # Errors
    ///
    /// A required variable is missing, or the password file cannot be read.
    pub fn from_env(env: Env<'_>) -> Result<Self, String> {
        Ok(Self {
            address: env("IGGY_ADDRESS").unwrap_or_else(|| "127.0.0.1:8090".to_owned()),
            username: env("IGGY_USERNAME").unwrap_or_else(|| "iggy".to_owned()),
            password: secret(env, "IGGY_PASSWORD")?
                .ok_or("IGGY_PASSWORD or IGGY_PASSWORD_FILE is required")?,
            stream: required(env, "IGGY_STREAM")?,
            topic: required(env, "IGGY_TOPIC")?,
            consumer: env("IGGY_CONSUMER").unwrap_or_else(|| "edgewit".to_owned()),
        })
    }
}

fn required(env: Env<'_>, name: &str) -> Result<String, String> {
    env(name)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| format!("{name} is required"))
}

/// `name`, or the contents of the file `name_FILE` names, without its trailing newline.
fn secret(env: Env<'_>, name: &str) -> Result<Option<String>, String> {
    if let Some(value) = env(name).filter(|value| !value.is_empty()) {
        return Ok(Some(value));
    }
    let Some(path) = env(&format!("{name}_FILE")) else {
        return Ok(None);
    };
    let contents =
        std::fs::read_to_string(&path).map_err(|err| format!("{name}_FILE: {path}: {err}"))?;
    let value = contents.trim_end_matches(['\r', '\n']).to_owned();
    if value.is_empty() {
        return Err(format!("{name}_FILE: {path} is empty"));
    }
    Ok(Some(value))
}

fn number(
    env: Env<'_>,
    name: &str,
    default: usize,
    min: usize,
    max: usize,
) -> Result<usize, String> {
    let Some(value) = env(name) else {
        return Ok(default);
    };
    match value.parse::<usize>() {
        Ok(number) if (min..=max).contains(&number) => Ok(number),
        _ => Err(format!(
            "{name}: {value}: expected a whole number from {min} to {max}"
        )),
    }
}

#[cfg(test)]
mod tests;
