//! The connection to a remote: HTTP/1.1, over TLS for `https`, to the address its name had when the copy began. The
//! name is resolved once, so it cannot point elsewhere between the check and a request.

use std::{
    net::{IpAddr, SocketAddr},
    sync::Arc,
    time::Duration,
};

use axum::{
    body::Bytes,
    http::{HeaderValue, Method, Request, StatusCode, header},
};
use edgewit_core::error::{ErrorKind, IndexError};
use http_body_util::{BodyExt, Full};
use hyper::{body::Incoming, client::conn::http1};
use hyper_util::rt::TokioIo;
use rustls::{ClientConfig, pki_types::ServerName};
use tokio::{
    io::{AsyncRead, AsyncWrite},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;

use super::{Remote, Remotes};

/// The largest answer that is read, as in OpenSearch.
const LARGEST: usize = 100 << 20;

/// How much of a refusal is kept in the error.
const LONGEST_REFUSAL: usize = 64 << 10;

/// An open connection, opened again when the remote has closed it between two requests.
pub(super) struct Connection<'a> {
    remote: &'a Remote,
    addresses: Vec<SocketAddr>,
    tls: Option<Arc<ClientConfig>>,
    sender: Option<http1::SendRequest<Full<Bytes>>>,
}

impl Remotes {
    /// Checks that `remote` is allowed, by its name and by the addresses the name has, and prepares the connection.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a remote that is not allowed, `unknown_host_exception` for a name without an
    /// address.
    pub(super) async fn connect<'a>(
        &self,
        remote: &'a Remote,
    ) -> Result<Connection<'a>, IndexError> {
        let named = remote.address();
        if !self.allows(&named) {
            return Err(IndexError::illegal_argument(format!(
                "[{named}] not allowlisted in reindex.remote.allowlist"
            )));
        }
        let host = remote.bare_host();
        let found: Vec<SocketAddr> = timeout(
            remote.connect_timeout,
            tokio::net::lookup_host((host, remote.port)),
        )
        .await
        .ok()
        .and_then(Result::ok)
        .into_iter()
        .flatten()
        .collect();
        if found.is_empty() {
            return Err(IndexError::of(
                ErrorKind::UnknownHostException,
                format!("{host}: Name or service not known"),
            ));
        }
        let literal = host == "localhost" || host.parse::<IpAddr>().is_ok();
        let addresses: Vec<SocketAddr> = found
            .iter()
            .copied()
            .filter(|address| literal || !is_own(address.ip()) || self.allows(&address.to_string()))
            .collect();
        if addresses.is_empty() {
            return Err(IndexError::illegal_argument(format!(
                "[{named}] is the address [{}], which is not allowlisted in reindex.remote.allowlist",
                found[0].ip()
            )));
        }
        Ok(Connection {
            remote,
            addresses,
            tls: self.tls.clone().filter(|_| remote.https),
            sender: None,
        })
    }
}

/// Whether `ip` leads to this machine or to its link, where a cloud keeps the credentials of its machines. A name on
/// the allowlist that suddenly points there is not followed.
pub(super) fn is_own(ip: IpAddr) -> bool {
    match ip.to_canonical() {
        IpAddr::V4(ip) => ip.is_loopback() || ip.is_link_local() || ip.is_unspecified(),
        IpAddr::V6(ip) => ip.is_loopback() || ip.is_unicast_link_local() || ip.is_unspecified(),
    }
}

impl Connection<'_> {
    /// Sends `method path` with the JSON `body`, and answers the body of a success.
    ///
    /// # Errors
    ///
    /// The remote cannot be reached, is too slow, or answers anything but a JSON success. A redirect is an error too.
    pub async fn ask(
        &mut self,
        method: &Method,
        path: &str,
        body: String,
    ) -> Result<Vec<u8>, IndexError> {
        let path = format!("{}{path}", self.remote.prefix);
        let request = self.request(method, &path, body)?;
        let patience = self.remote.socket_timeout;
        let mut sender = self.sender().await?;
        let answer = timeout(patience, sender.send_request(request))
            .await
            .map_err(|_| slow(patience))?
            .map_err(|err| self.lost(&err))?;
        let status = answer.status();
        let json = answer
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|kind| kind.to_str().ok())
            .is_some_and(|kind| kind.contains("json"));
        let body = self.read(answer.into_body()).await?;
        self.sender = Some(sender);
        if status.is_success() && json {
            return Ok(body);
        }
        Err(if status.is_success() {
            IndexError::of(
                ErrorKind::Exception,
                "Response didn't include supported Content-Type, remote is likely not an OpenSearch instance",
            )
        } else if status.is_redirection() {
            IndexError::of(
                ErrorKind::Exception,
                format!("the remote answered the redirect [{status}], which is not followed"),
            )
        } else {
            self.refused(status, method, &path, &body)
        })
    }

    fn request(
        &self,
        method: &Method,
        path: &str,
        body: String,
    ) -> Result<Request<Full<Bytes>>, IndexError> {
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .body(Full::new(Bytes::from(body)))
            .map_err(|err| IndexError::illegal_argument(format!("[{path}]: {err}")))?;
        let host = HeaderValue::try_from(self.remote.address())
            .map_err(|err| IndexError::illegal_argument(format!("[host]: {err}")))?;
        let headers = request.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
        headers.extend(self.remote.headers.clone());
        headers.insert(header::HOST, host);
        Ok(request)
    }

    /// The connection of the last request while it is still open, else a new one. A request that was sent is never
    /// sent again: it would skip a batch of the scroll.
    async fn sender(&mut self) -> Result<http1::SendRequest<Full<Bytes>>, IndexError> {
        if let Some(mut sender) = self.sender.take()
            && sender.ready().await.is_ok()
        {
            return Ok(sender);
        }
        let stream = self.reach().await?;
        let Some(tls) = &self.tls else {
            return self.handshake(stream).await;
        };
        let name = ServerName::try_from(self.remote.bare_host().to_owned())
            .map_err(|err| IndexError::of(ErrorKind::SslException, err.to_string()))?;
        let connector = TlsConnector::from(Arc::clone(tls));
        let stream = timeout(self.remote.connect_timeout, connector.connect(name, stream))
            .await
            .map_err(|_| slow(self.remote.connect_timeout))?
            .map_err(|err| IndexError::of(ErrorKind::SslException, err.to_string()))?;
        self.handshake(stream).await
    }

    /// A TCP connection to the first address that answers.
    async fn reach(&self) -> Result<TcpStream, IndexError> {
        let mut last = None;
        for address in &self.addresses {
            let why = match timeout(self.remote.connect_timeout, TcpStream::connect(address)).await
            {
                Ok(Ok(stream)) => {
                    let _ = stream.set_nodelay(true);
                    return Ok(stream);
                }
                Ok(Err(err)) => err.to_string(),
                Err(_) => format!("no answer within {:?}", self.remote.connect_timeout),
            };
            last = Some((address, why));
        }
        let (address, why) = last.map_or_else(
            || (String::new(), "no address".to_owned()),
            |(address, why)| (address.ip().to_string(), why),
        );
        Err(IndexError::of(
            ErrorKind::HttpHostConnectException,
            format!(
                "Connect to {} [/{address}] failed: {why}",
                self.remote.url()
            ),
        ))
    }

    async fn handshake(
        &self,
        stream: impl AsyncRead + AsyncWrite + Unpin + Send + 'static,
    ) -> Result<http1::SendRequest<Full<Bytes>>, IndexError> {
        let (sender, connection) = http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|err| self.lost(&err))?;
        // Ends when the sender is dropped, or when the remote closes the connection.
        tokio::spawn(async move { drop(connection.await) });
        Ok(sender)
    }

    /// The whole of `body`, as long as it keeps coming and is not too large.
    async fn read(&self, mut body: Incoming) -> Result<Vec<u8>, IndexError> {
        let patience = self.remote.socket_timeout;
        let mut read = Vec::new();
        while let Some(frame) = timeout(patience, body.frame())
            .await
            .map_err(|_| slow(patience))?
        {
            let frame = frame.map_err(|err| self.lost(&err))?;
            if let Some(data) = frame.data_ref() {
                if read.len() + data.len() > LARGEST {
                    return Err(IndexError::illegal_argument(
                        "Remote responded with a chunk that was too large. Use a smaller batch size.",
                    ));
                }
                read.extend_from_slice(data);
            }
        }
        Ok(read)
    }

    fn lost(&self, err: &hyper::Error) -> IndexError {
        IndexError::of(
            ErrorKind::IoException,
            format!("{}: {err}", self.remote.url()),
        )
    }

    /// OpenSearch's error for a status that is no success: the status and body of the remote, and the request.
    fn refused(&self, status: StatusCode, method: &Method, path: &str, body: &[u8]) -> IndexError {
        let body = String::from_utf8_lossy(&body[..body.len().min(LONGEST_REFUSAL)]);
        let cause = format!(
            "method [{method}], host [{}], URI [{path}], status line [HTTP/1.1 {status}]\n{body}",
            self.remote.url()
        );
        IndexError::of(
            ErrorKind::RemoteStatusException(status.as_u16()),
            format!("body={body}"),
        )
        .with_caused_by(IndexError::of(ErrorKind::ResponseException, cause))
    }
}

fn slow(patience: Duration) -> IndexError {
    IndexError::of(
        ErrorKind::SocketTimeoutException,
        format!("{} MILLISECONDS", patience.as_millis()),
    )
}
