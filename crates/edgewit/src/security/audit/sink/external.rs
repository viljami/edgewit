//! The `external_opensearch` sink: the events into the daily index of another OpenSearch (or Edgewit) cluster, through
//! its `_bulk` API, as the plugin's `ExternalOpenSearchSink` indexes them: `http_endpoints` tried in order, HTTPS with
//! `enable_ssl`, basic authentication with `username` and `password`, a client certificate with
//! `enable_ssl_client_auth`. Each index is created first, once per process, with the internal sink's settings, for a
//! cluster that does not create indices on write (Edgewit); a refused creation is only logged, since the cluster may
//! still create it. Events it cannot take go to the server log instead.

use std::{collections::HashSet, sync::Mutex, time::Duration};

use axum::body::Bytes;
use axum::http::{HeaderMap, HeaderValue, Method, header};
use edgewit_cluster::client::Client;
use serde_json::Value;

use super::tls::{self, Verify};
use crate::config::audit::Audit;

/// How long a node has to answer.
const TIMEOUT: Duration = Duration::from_secs(30);

/// The external cluster and the client that reaches it.
pub struct External {
    client: Client,
    /// `host:port` of each node, tried in order.
    endpoints: Vec<String>,
    /// The indices created, or tried.
    created: Mutex<HashSet<String>>,
}

impl External {
    /// The cluster `settings` describe; `localhost:9200` without `http_endpoints`, as in the plugin.
    ///
    /// # Errors
    ///
    /// A TLS file cannot be read.
    pub fn new(settings: &Audit) -> Result<Self, String> {
        let tls = settings
            .enable_ssl
            .then(|| {
                let authorities = settings
                    .pemtrustedcas_filepath
                    .as_deref()
                    .map(|file| (file, "security.audit.pemtrustedcas_filepath"));
                let verify = if settings.verify_hostnames {
                    Verify::Full
                } else {
                    Verify::Chain
                };
                let identity = settings
                    .enable_ssl_client_auth
                    .then_some(())
                    .and(settings.pemcert_filepath.as_deref())
                    .zip(settings.pemkey_filepath.as_deref())
                    .map(|(cert, key)| {
                        (
                            (cert, "security.audit.pemcert_filepath"),
                            (key, "security.audit.pemkey_filepath"),
                        )
                    });
                tls::config(authorities.as_slice(), verify, identity)
            })
            .transpose()?;
        let mut endpoints: Vec<String> = settings
            .http_endpoints
            .iter()
            .map(|endpoint| {
                endpoint
                    .trim_start_matches("https://")
                    .trim_start_matches("http://")
                    .trim_end_matches('/')
                    .to_owned()
            })
            .collect();
        if endpoints.is_empty() {
            tracing::error!(
                "no security.audit.http_endpoints for external_opensearch, falling back to localhost:9200"
            );
            endpoints.push("localhost:9200".to_owned());
        }
        Ok(Self {
            client: Client::with_tls(super::basic(settings), tls),
            endpoints,
            created: Mutex::default(),
        })
    }

    /// Indexes `events` into `index` on the first node that takes them, refreshed at once as the plugin's are.
    ///
    /// # Errors
    ///
    /// No node took them: the last node's error.
    pub async fn write(&self, index: &str, events: &[Value]) -> Result<(), String> {
        let body = Bytes::from(super::bulk_body(index, events));
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/x-ndjson"),
        );
        let mut last = String::new();
        for endpoint in &self.endpoints {
            if let Err(err) = self.create(endpoint, index).await {
                last = format!("{endpoint}: {err}");
                continue;
            }
            let sent = self
                .client
                .send(
                    endpoint,
                    Method::POST,
                    "/_bulk?refresh=true",
                    &headers,
                    body.clone(),
                    TIMEOUT,
                )
                .await;
            let answer = match sent {
                Ok(reply) if reply.status.is_success() => {
                    serde_json::from_slice(&reply.body).unwrap_or(Value::Null)
                }
                Ok(reply) => {
                    last = format!("{endpoint} answered {}", reply.status);
                    continue;
                }
                Err(err) => {
                    last = format!("{endpoint}: {err}");
                    continue;
                }
            };
            return super::bulk_error(&answer).map_or(Ok(()), Err);
        }
        Err(last)
    }

    /// Creates `index` on `endpoint` unless it was created or tried before.
    ///
    /// # Errors
    ///
    /// The node cannot be reached.
    async fn create(&self, endpoint: &str, index: &str) -> Result<(), String> {
        if self
            .created
            .lock()
            .is_ok_and(|created| created.contains(index))
        {
            return Ok(());
        }
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        let body = super::INDEX_SETTINGS.to_string();
        let reply = self
            .client
            .send(
                endpoint,
                Method::PUT,
                &format!("/{index}"),
                &headers,
                Bytes::from(body),
                TIMEOUT,
            )
            .await
            .map_err(|err| err.to_string())?;
        let answer: Value = serde_json::from_slice(&reply.body).unwrap_or(Value::Null);
        let exists = answer["error"]["type"] == "resource_already_exists_exception";
        if !reply.status.is_success() && !exists {
            tracing::warn!(
                "cannot create the audit index [{index}] on {endpoint} ({}); writing to it anyway",
                reply.status
            );
        }
        if let Ok(mut created) = self.created.lock() {
            created.insert(index.to_owned());
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;
