//! The configured targets (ADR 0129) and the requests to them: over HTTP or HTTPS, with Basic authentication, no
//! redirect followed.

use std::{collections::BTreeMap, path::PathBuf, time::Duration};

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderValue, Method, header},
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_cluster::client::Client;
use serde_json::Value;

use super::{
    bulk::{Batch, Verdict, judge, refused_whole, retry},
    store::Failure,
};
use crate::{
    config::{audit::Secret, forward::Forward},
    security::audit::sink::tls::{self, Verify},
};

/// How long a target has to answer a `_bulk`.
const TIMEOUT: Duration = Duration::from_secs(60);

/// Where a target's password comes from.
#[derive(Debug)]
enum Password {
    Value(Secret),
    /// Read for every request, so a changed one is used at once.
    File(PathBuf),
}

/// One target and the client that reaches it.
#[derive(Debug)]
pub struct Target {
    client: Client,
    /// `host:port`.
    address: String,
    login: Option<(String, Password)>,
}

/// The targets, by name.
#[derive(Debug, Default)]
pub struct Targets(BTreeMap<String, Target>);

impl Targets {
    /// The targets `config` describes.
    ///
    /// # Errors
    ///
    /// A `ca_file` cannot be read.
    pub fn new(config: &Forward) -> Result<Self, String> {
        let mut targets = BTreeMap::new();
        for (name, target) in &config.targets {
            let Some((https, address)) = target.address() else {
                return Err(format!("forward.targets.{name}.url is not usable"));
            };
            let tls = https
                .then(|| {
                    let authorities = target
                        .ca_file
                        .as_deref()
                        .map(|file| (file, "forward.targets.*.ca_file"));
                    tls::config(authorities.as_slice(), Verify::Full, None)
                })
                .transpose()?;
            if !https && target.username.is_some() {
                tracing::warn!(
                    "forward.targets.{name}: the password is sent unencrypted; use an https:// url"
                );
            }
            let password = match (&target.password, &target.password_file) {
                (Some(password), _) => Some(Password::Value(password.clone())),
                (None, Some(file)) => {
                    let key = format!("forward.targets.{name}.password_file");
                    if let Some(warning) = crate::secret_file::exposure_warning(file, &key) {
                        tracing::warn!("{warning}");
                    }
                    Some(Password::File(file.clone()))
                }
                (None, None) => None,
            };
            let target = Target {
                client: Client::with_tls(None, tls),
                address,
                login: target.username.clone().zip(password),
            };
            targets.insert(name.clone(), target);
        }
        Ok(Self(targets))
    }

    #[must_use]
    pub fn get(&self, name: &str) -> Option<&Target> {
        self.0.get(name)
    }
}

impl Target {
    /// Sends `batch` and says what the answer means.
    pub async fn send(&self, batch: Batch) -> Verdict {
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/x-ndjson"),
        );
        match self.authorization() {
            Ok(Some(value)) => {
                headers.insert(header::AUTHORIZATION, value);
            }
            Ok(None) => {}
            Err(failure) => return Verdict::Later(failure),
        }
        let sent = self
            .client
            .send(
                &self.address,
                Method::POST,
                "/_bulk",
                &headers,
                Bytes::from(batch.body),
                TIMEOUT,
            )
            .await;
        match sent {
            Err(err) => Verdict::Later(retry("connect_exception", err.to_string())),
            Ok(reply) if !reply.status.is_success() => {
                Verdict::Later(refused_whole(reply.status.as_u16(), &reply.body))
            }
            Ok(reply) => {
                let answer: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
                judge(&answer, batch.operations)
            }
        }
    }

    /// The `Authorization` of a request, marked sensitive, so it is never logged.
    fn authorization(&self) -> Result<Option<HeaderValue>, Failure> {
        let Some((user, password)) = &self.login else {
            return Ok(None);
        };
        let unusable = |reason: String| retry("password_exception", reason);
        let password = match password {
            Password::Value(secret) => secret.0.clone(),
            Password::File(file) => std::fs::read_to_string(file)
                .map(|text| text.trim_end_matches(['\r', '\n']).to_owned())
                .map_err(|err| unusable(format!("cannot read password_file: {err}")))?,
        };
        basic(user, &password)
            .map(Some)
            .ok_or_else(|| unusable("the password cannot be sent".to_owned()))
    }
}

/// The `Authorization` of Basic authentication, marked sensitive, so it is never logged.
pub(crate) fn basic(user: &str, password: &str) -> Option<HeaderValue> {
    let encoded = STANDARD.encode(format!("{user}:{password}"));
    let mut value = HeaderValue::from_str(&format!("Basic {encoded}")).ok()?;
    value.set_sensitive(true);
    Some(value)
}

#[cfg(test)]
mod tests;
