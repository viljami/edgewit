//! How a connector calls its server: how long it waits, and how it tries again when the server is busy.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{
    Refusal,
    fields::{Fields, object, text, unsupported},
};

/// `client_config` of a connector, with OpenSearch's defaults.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientConfig {
    /// Kept and shown only: Edgewit opens a connection for each request.
    pub max_connection: i64,
    /// How many seconds the server has to take a connection.
    pub connection_timeout: u64,
    /// How many seconds the server has to answer.
    pub read_timeout: u64,
    /// How long to wait before the first retry.
    pub retry_backoff_millis: u64,
    /// How many seconds the retries may take together.
    pub retry_timeout_seconds: u64,
    /// How often to try again when the server says that it is busy; -1 for as long as `retry_timeout_seconds` allows.
    pub max_retry_times: i64,
    /// `constant`, `exponential_equal_jitter` or `exponential_full_jitter`.
    pub retry_backoff_policy: String,
    pub skip_ssl_verification: bool,
    pub mutual_tls_enabled: bool,
}

const POLICIES: [&str; 3] = [
    "constant",
    "exponential_equal_jitter",
    "exponential_full_jitter",
];

impl Default for ClientConfig {
    fn default() -> Self {
        Self {
            max_connection: 30,
            connection_timeout: 30,
            read_timeout: 30,
            retry_backoff_millis: 200,
            retry_timeout_seconds: 30,
            max_retry_times: 0,
            retry_backoff_policy: POLICIES[0].to_owned(),
            skip_ssl_verification: false,
            mutual_tls_enabled: false,
        }
    }
}

impl ClientConfig {
    /// The configuration that `value` describes.
    ///
    /// # Errors
    ///
    /// A value cannot be used.
    pub fn read(value: &Value) -> Result<Self, Refusal> {
        let fields = object(value, "client_config")?;
        unsupported(fields, &["skip_ssl_verification", "mutual_tls_enabled"])?;
        let default = Self::default();
        let policy = text(fields, "retry_backoff_policy")?.map(|name| name.to_lowercase());
        if let Some(unknown) = policy.as_deref().filter(|name| !POLICIES.contains(name)) {
            return Err(Refusal::bad(format!(
                "Unsupported retry backoff policy [{unknown}]. Please use one of [{}]",
                POLICIES.join(", ")
            )));
        }
        Ok(Self {
            max_connection: number(fields, "max_connection")?.unwrap_or(default.max_connection),
            connection_timeout: number(fields, "connection_timeout")?
                .unwrap_or(default.connection_timeout),
            read_timeout: number(fields, "read_timeout")?.unwrap_or(default.read_timeout),
            retry_backoff_millis: number(fields, "retry_backoff_millis")?
                .unwrap_or(default.retry_backoff_millis),
            retry_timeout_seconds: number(fields, "retry_timeout_seconds")?
                .unwrap_or(default.retry_timeout_seconds),
            max_retry_times: number(fields, "max_retry_times")?.unwrap_or(default.max_retry_times),
            retry_backoff_policy: policy.unwrap_or(default.retry_backoff_policy),
            ..default
        })
    }

    /// How many milliseconds to wait before the retry `tried`, from 0; `None` when it is not to be tried again. The
    /// policies with jitter take a share of the time by `random`.
    #[must_use]
    pub fn wait(&self, tried: u32, random: u64) -> Option<u64> {
        if u64::try_from(self.max_retry_times).is_ok_and(|most| u64::from(tried) >= most) {
            return None;
        }
        let grown = self
            .retry_backoff_millis
            .saturating_mul(1 << tried.min(20))
            .min(self.retry_timeout_seconds.saturating_mul(1000));
        Some(match self.retry_backoff_policy.as_str() {
            "exponential_equal_jitter" => grown / 2 + random % (grown / 2 + 1),
            "exponential_full_jitter" => random % grown.saturating_add(1).max(1),
            _ => self.retry_backoff_millis,
        })
    }
}

fn number<T: std::str::FromStr>(fields: &Fields, name: &str) -> Result<Option<T>, Refusal> {
    let Some(text) = text(fields, name)? else {
        return Ok(None);
    };
    let number = text.parse();
    number
        .map(Some)
        .map_err(|_| Refusal::bad(format!("[{name}] must be a whole number, not [{text}]")))
}

#[cfg(test)]
mod tests;
