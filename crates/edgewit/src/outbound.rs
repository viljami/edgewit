//! A request to a server of somebody else, such as a webhook (ADR 0194) or a model server (ADR 0340), over a connection
//! that is open. It follows no redirect.

pub mod aws;

use std::time::Duration;

use axum::{
    body::Bytes,
    http::{HeaderMap, HeaderName, HeaderValue, Method, Request, Response, Uri, header},
};
use http_body_util::Full;
use hyper::{body::Incoming, client::conn::http1};
use hyper_util::rt::TokioIo;

use tokio::time::timeout;

use crate::notifications::connect::{Connector, Failure, Stream};

/// Headers that say where a request goes and where it ends, which are not for others to set.
const OURS: [HeaderName; 5] = [
    header::HOST,
    header::CONTENT_LENGTH,
    header::TRANSFER_ENCODING,
    header::CONNECTION,
    header::UPGRADE,
];

/// What `url` names as its host, with its port, but without the user and password that it can hold.
///
/// # Errors
///
/// It has no host.
pub fn host(url: &Uri) -> Result<String, String> {
    let host = url.host().ok_or("the url has no host")?;
    let port = url.port();
    Ok(port.map_or_else(|| host.to_owned(), |port| format!("{host}:{port}")))
}

/// The answer to a `GET` of `url`, which has `patience` to connect and again to answer. The server may be in a private
/// network when `private` says so.
///
/// # Errors
///
/// Why there is none.
pub async fn get(
    connector: &Connector,
    url: &Uri,
    patience: Duration,
    private: bool,
) -> Result<Response<Incoming>, Failure> {
    let https = url.scheme_str() == Some("https");
    let name = url.host().unwrap_or_default();
    let port = url.port_u16().unwrap_or(if https { 443 } else { 80 });
    let opened = connector.open_within(name, port, patience, private).await?;
    let stream: Box<dyn Stream> = if https {
        let encrypted = connector.encrypt(name, opened).await;
        Box::new(encrypted.map_err(Failure::Other)?)
    } else {
        Box::new(opened)
    };
    let agent = concat!("Edgewit/", env!("CARGO_PKG_VERSION"));
    let headers = HeaderMap::from_iter([(header::USER_AGENT, HeaderValue::from_static(agent))]);
    let answer = exchange(stream, url, Method::GET, headers, Bytes::new());
    let answer = timeout(patience, answer).await;
    let late = |_| format!("no answer within {} seconds", patience.as_secs());
    answer
        .map_err(late)
        .and_then(|answer| answer)
        .map_err(Failure::Other)
}

/// Sends a request over `stream`, and gives the answer once its headers are there.
///
/// # Errors
///
/// Why there is none.
pub async fn exchange(
    stream: Box<dyn Stream>,
    url: &Uri,
    method: Method,
    mut headers: HeaderMap,
    body: Bytes,
) -> Result<Response<Incoming>, String> {
    let named = HeaderValue::try_from(host(url)?).map_err(|err| err.to_string())?;
    let path = url.path_and_query().map_or("/", |path| path.as_str());
    let mut request = Request::builder()
        .method(method)
        .uri(path)
        .body(Full::new(body))
        .map_err(|err| err.to_string())?;
    for name in OURS {
        headers.remove(name);
    }
    headers.insert(header::HOST, named);
    *request.headers_mut() = headers;
    let (mut sender, connection) = http1::handshake(TokioIo::new(stream))
        .await
        .map_err(|err| err.to_string())?;
    // Ends when the sender is dropped, or when the server closes the connection.
    tokio::spawn(async move { drop(connection.await) });
    let answer = sender.send_request(request).await;
    answer.map_err(|err| err.to_string())
}
