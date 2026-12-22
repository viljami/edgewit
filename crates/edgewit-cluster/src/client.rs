//! The transport client (ADR 0022): HTTP/1.1 between nodes, on each node's transport address. Raft messages and the
//! node's own requests (join, forwarded API requests, shard searches) all go through it. When auth is enabled, every
//! request carries the cluster's token; the header is marked sensitive, so it is never logged. With transport TLS the
//! client speaks HTTPS and presents this node's certificate.

use std::{fmt, time::Duration};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Method, Request, StatusCode, header};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client as Http, connect::HttpConnector},
    rt::TokioExecutor,
};
use serde::{Serialize, de::DeserializeOwned};

/// Why a request between nodes failed.
#[derive(Debug, Clone)]
pub struct Error {
    /// The node could not be reached at all, so the request was never sent.
    pub unreachable: bool,
    pub message: String,
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

impl From<String> for Error {
    fn from(message: String) -> Self {
        Self::other(message)
    }
}

impl Error {
    fn other(message: impl fmt::Display) -> Self {
        Self {
            unreachable: false,
            message: message.to_string(),
        }
    }
}

/// A node's answer.
#[derive(Debug, Clone)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

/// The client. Clones share its connections.
#[derive(Clone)]
pub struct Client {
    http: Http<HttpsConnector<HttpConnector>, Full<Bytes>>,
    authorization: Option<header::HeaderValue>,
    /// `https` with transport TLS, else `http`.
    scheme: &'static str,
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Client").finish_non_exhaustive()
    }
}

impl Client {
    /// A client that sends `authorization` (already marked sensitive) with every request, when set.
    #[must_use]
    pub fn new(authorization: Option<header::HeaderValue>) -> Self {
        Self::with_tls(authorization, None)
    }

    /// As [`Client::new`], speaking HTTPS with `tls` when it is set.
    ///
    /// # Panics
    ///
    /// Never: ring, the crate's rustls provider, supports rustls's default protocol versions.
    #[must_use]
    pub fn with_tls(
        authorization: Option<header::HeaderValue>,
        tls: Option<rustls::ClientConfig>,
    ) -> Self {
        let mut connector = HttpConnector::new();
        connector.set_nodelay(true);
        connector.set_connect_timeout(Some(Duration::from_secs(3)));
        connector.enforce_http(false);
        let scheme = if tls.is_some() { "https" } else { "http" };
        // Without TLS the connector only ever sees `http://`; its TLS config then trusts nothing.
        let config = tls.unwrap_or_else(|| {
            rustls::ClientConfig::builder_with_provider(edgewit_crypto::provider())
                .with_safe_default_protocol_versions()
                .expect("ring supports rustls's default protocol versions")
                .with_root_certificates(rustls::RootCertStore::empty())
                .with_no_client_auth()
        });
        let connector = HttpsConnectorBuilder::new()
            .with_tls_config(config)
            .https_or_http()
            .enable_http1()
            .wrap_connector(connector);
        Self {
            http: Http::builder(TokioExecutor::new())
                .pool_idle_timeout(Duration::from_secs(60))
                .build(connector),
            authorization,
            scheme,
        }
    }

    /// Sends `method path` with `headers` and `body` to the node at `addr` (`host:port`), and waits at most `timeout`
    /// for the whole answer.
    ///
    /// # Errors
    ///
    /// The node cannot be reached, or the answer does not arrive in time.
    pub async fn send(
        &self,
        addr: &str,
        method: Method,
        path: &str,
        headers: &HeaderMap,
        body: Bytes,
        timeout: Duration,
    ) -> Result<Reply, Error> {
        let mut request = Request::builder()
            .method(method)
            .uri(format!("{}://{addr}{path}", self.scheme))
            .body(Full::new(body))
            .map_err(Error::other)?;
        for (name, value) in headers {
            request.headers_mut().append(name, value.clone());
        }
        if let Some(authorization) = &self.authorization {
            request
                .headers_mut()
                .insert(header::AUTHORIZATION, authorization.clone());
        }
        let exchange = async {
            let response = self.http.request(request).await.map_err(|err| Error {
                unreachable: err.is_connect(),
                message: format!("{addr}: {err}"),
            })?;
            let (parts, body) = response.into_parts();
            let body = body.collect().await.map_err(Error::other)?.to_bytes();
            Ok(Reply {
                status: parts.status,
                headers: parts.headers,
                body,
            })
        };
        tokio::time::timeout(timeout, exchange)
            .await
            .map_err(|_| Error::other(format!("{addr}: no answer within {timeout:?}")))?
    }

    /// POSTs `request` as JSON to `path` on `addr` and parses the JSON answer.
    ///
    /// # Errors
    ///
    /// Those of [`Client::send`], an answer that is not a success, or one that does not parse.
    pub async fn post_json<Req: Serialize, Resp: DeserializeOwned>(
        &self,
        addr: &str,
        path: &str,
        request: &Req,
        timeout: Duration,
    ) -> Result<Resp, Error> {
        let body = serde_json::to_vec(request).map_err(Error::other)?;
        let mut headers = HeaderMap::new();
        headers.insert(
            header::CONTENT_TYPE,
            header::HeaderValue::from_static("application/json"),
        );
        let reply = self
            .send(
                addr,
                Method::POST,
                path,
                &headers,
                Bytes::from(body),
                timeout,
            )
            .await?;
        if !reply.status.is_success() {
            return Err(Error::other(format!(
                "{addr}{path}: HTTP {}: {}",
                reply.status,
                String::from_utf8_lossy(&reply.body)
            )));
        }
        serde_json::from_slice(&reply.body)
            .map_err(|err| Error::other(format!("{addr}{path}: {err}")))
    }
}
