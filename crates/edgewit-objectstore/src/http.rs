//! The HTTP client the object stores share (ADR 0069): HTTP/1.1, HTTPS with rustls on ring, trusting the system's
//! authorities. Stores are used from blocking threads, where [`send`] waits on the current Tokio runtime.

use std::{io, sync::OnceLock, time::Duration};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{HeaderMap, Method, Request, StatusCode};
use hyper_rustls::{HttpsConnector, HttpsConnectorBuilder};
use hyper_util::{
    client::legacy::{Client, connect::HttpConnector},
    rt::TokioExecutor,
};

/// How long a store has to answer one request whole.
const TIMEOUT: Duration = Duration::from_secs(120);

/// An answer.
#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

type Http = Client<HttpsConnector<HttpConnector>, Full<Bytes>>;

/// The shared client, built on first use.
///
/// # Panics
///
/// Never: ring, the crate's rustls provider, supports rustls's default protocol versions.
fn client() -> &'static Http {
    static CLIENT: OnceLock<Http> = OnceLock::new();
    CLIENT.get_or_init(|| {
        let mut roots = rustls::RootCertStore::empty();
        let found = rustls_native_certs::load_native_certs();
        for error in &found.errors {
            // HTTPS to a store that authority signed then fails, with its own error.
            tracing::warn!("a trusted authority could not be read: {error}");
        }
        roots.add_parsable_certificates(found.certs);
        let config = rustls::ClientConfig::builder_with_provider(edgewit_crypto::provider())
            .with_safe_default_protocol_versions()
            .expect("ring supports rustls's default protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut connector = HttpConnector::new();
        connector.set_connect_timeout(Some(Duration::from_secs(10)));
        connector.enforce_http(false);
        let connector = HttpsConnectorBuilder::new()
            .with_tls_config(config)
            .https_or_http()
            .enable_http1()
            .wrap_connector(connector);
        Client::builder(TokioExecutor::new())
            .pool_idle_timeout(Duration::from_secs(60))
            .build(connector)
    })
}

/// Sends `method url` with `headers` and `body`, waiting on the current Tokio runtime.
///
/// # Errors
///
/// There is no runtime, or those of [`ask`].
pub fn send(
    method: Method,
    url: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
) -> io::Result<Reply> {
    let runtime = tokio::runtime::Handle::try_current().map_err(io::Error::other)?;
    runtime.block_on(ask(method, url, headers, body))
}

/// The answer to `method url` with `headers` and `body`.
///
/// # Errors
///
/// The server cannot be reached, or it does not answer in time.
pub async fn ask(
    method: Method,
    url: &str,
    headers: &[(String, String)],
    body: Vec<u8>,
) -> io::Result<Reply> {
    let mut request = Request::builder()
        .method(method)
        .uri(url)
        .body(Full::new(Bytes::from(body)))
        .map_err(io::Error::other)?;
    for (name, value) in headers {
        let name =
            hyper::header::HeaderName::from_bytes(name.as_bytes()).map_err(io::Error::other)?;
        let value = hyper::header::HeaderValue::from_str(value).map_err(io::Error::other)?;
        request.headers_mut().append(name, value);
    }
    let exchange = async {
        let response = client()
            .request(request)
            .await
            .map_err(|err| io::Error::other(format!("{url}: {err}")))?;
        let (parts, body) = response.into_parts();
        let body = body.collect().await.map_err(io::Error::other)?.to_bytes();
        Ok(Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        })
    };
    tokio::time::timeout(TIMEOUT, exchange).await.map_err(|_| {
        io::Error::new(
            io::ErrorKind::TimedOut,
            format!("{url}: no answer within {TIMEOUT:?}"),
        )
    })?
}

/// `reply` when it is a success, else an error with its status and the start of its body.
///
/// # Errors
///
/// The status is not a success.
pub fn ok(reply: Reply) -> io::Result<Reply> {
    if reply.status.is_success() {
        return Ok(reply);
    }
    let body = String::from_utf8_lossy(&reply.body);
    let start: String = body.chars().take(300).collect();
    Err(io::Error::other(format!(
        "the store answered {}: {start}",
        reply.status
    )))
}
