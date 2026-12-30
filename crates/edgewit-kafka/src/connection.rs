//! One connection to a broker: a request at a time, each in the newest version that both know.

use std::{fmt::Debug, time::Duration};

use bytes::{Buf, BufMut, Bytes, BytesMut};
use kafka_protocol::{
    messages::{
        ApiVersionsRequest, RequestHeader, ResponseHeader, SaslAuthenticateRequest,
        SaslHandshakeRequest, api_versions_response::ApiVersion,
    },
    protocol::{
        Decodable, HeaderVersion, Request, StrBytes, VersionRange,
        encode_request_header_into_buffer,
    },
};
use tokio::{
    io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt},
    net::TcpStream,
    time::timeout,
};
use tokio_rustls::TlsConnector;

use crate::{Error, Security, scram, security::SignIn, tls};

/// How long a broker may take to be connected to and to say what it knows.
const PATIENCE: Duration = Duration::from_secs(10);

/// The newest versions of the requests that sign in.
const HANDSHAKE: i16 = 1;
const AUTHENTICATE: i16 = 2;

/// The longest answer. It keeps something that is no broker from filling the memory.
const LONGEST: u32 = 256 << 20;

/// What a connection reads from and writes to, encrypted or not.
trait Stream: AsyncRead + AsyncWrite + Debug + Send + Sync + Unpin {}

impl<S: AsyncRead + AsyncWrite + Debug + Send + Sync + Unpin> Stream for S {}

/// How every connection of a reader is made.
pub struct Connector<'a> {
    client_id: &'a str,
    tls: Option<TlsConnector>,
    sign_in: Option<&'a SignIn>,
}

impl<'a> Connector<'a> {
    pub fn new(client_id: &'a str, security: &'a Security) -> Result<Self, Error> {
        Ok(Self {
            client_id,
            tls: security.tls.as_ref().map(tls::connector).transpose()?,
            sign_in: security.sign_in.as_ref(),
        })
    }

    /// Connects to the broker at `host:port`, and signs in.
    pub async fn open(&self, host: &str, port: u16) -> Result<Connection, Error> {
        let opened = timeout(PATIENCE, self.begin(host, port)).await;
        let opened = opened.unwrap_or_else(|late| Err(Error::failed(late)));
        opened.map_err(|why| Error::failed(format!("cannot connect to {host}:{port}: {why}")))
    }

    async fn begin(&self, host: &str, port: u16) -> Result<Connection, Error> {
        let stream = TcpStream::connect((host, port)).await;
        let stream = stream.map_err(Error::failed)?;
        stream.set_nodelay(true).map_err(Error::failed)?;
        let stream: Box<dyn Stream> = match &self.tls {
            Some(connector) => Box::new(tls::encrypt(connector, stream, host).await?),
            None => Box::new(stream),
        };
        let mut connection = Connection {
            stream,
            client_id: StrBytes::from_string(self.client_id.to_owned()),
            known: Vec::new(),
            asked: 0,
        };
        // Every broker knows the first version of this one.
        let request = ApiVersionsRequest::default();
        let answer = connection.exchange(&request, 0, PATIENCE).await?;
        Error::check(answer.error_code)?;
        connection.known = answer.api_keys;
        if let Some(sign_in) = self.sign_in {
            connection.sign_in(sign_in).await?;
        }
        Ok(connection)
    }
}

#[derive(Debug)]
pub struct Connection {
    stream: Box<dyn Stream>,
    client_id: StrBytes,
    /// The versions of the requests that the broker knows.
    known: Vec<ApiVersion>,
    asked: i32,
}

impl Connection {
    async fn sign_in(&mut self, sign_in: &SignIn) -> Result<(), Error> {
        let SignIn {
            mechanism,
            user,
            password,
        } = sign_in;
        let name = StrBytes::from_static_str(mechanism.as_str());
        let request = SaslHandshakeRequest::default().with_mechanism(name);
        let answer = self.ask(&request, HANDSHAKE, PATIENCE).await?;
        Error::check(answer.error_code)?;
        let Some(client) = scram::Client::new(*mechanism, user)? else {
            let message = format!("\0{user}\0{password}");
            return self.tell(message).await.map(drop);
        };
        let asked = self.tell(client.first()).await?;
        let proof = client.prove(password, &asked)?;
        let answer = self.tell(proof.message.clone()).await?;
        proof.check(&answer)
    }

    /// Sends one `message` of a sign-in, and returns the broker's.
    async fn tell(&mut self, message: String) -> Result<Bytes, Error> {
        let request = SaslAuthenticateRequest::default().with_auth_bytes(message.into());
        let answer = self.ask(&request, AUTHENTICATE, PATIENCE).await?;
        match (answer.error_code, answer.error_message) {
            (0, _) => Ok(answer.auth_bytes),
            (_, Some(why)) => Err(Error::failed(why)),
            (code, None) => Error::check(code).map(|()| Bytes::new()),
        }
    }

    /// Sends `request` in the newest version up to `newest` that the broker knows, and waits for its answer for `patience`.
    pub async fn ask<R: Request>(
        &mut self,
        request: &R,
        newest: i16,
        patience: Duration,
    ) -> Result<R::Response, Error> {
        let known = self.known.iter().find(|known| known.api_key == R::KEY);
        let theirs = known.map(|known| VersionRange {
            min: known.min_version,
            max: known.max_version.min(newest),
        });
        let both = theirs
            .map(|theirs| theirs.intersect(&R::VERSIONS))
            .filter(|both| !both.is_empty())
            .ok_or_else(|| Error::failed("the broker's version is not supported"))?;
        self.exchange(request, both.max, patience).await
    }

    async fn exchange<R: Request>(
        &mut self,
        request: &R,
        version: i16,
        patience: Duration,
    ) -> Result<R::Response, Error> {
        self.asked = self.asked.wrapping_add(1);
        let header = RequestHeader::default()
            .with_request_api_key(R::KEY)
            .with_request_api_version(version)
            .with_correlation_id(self.asked)
            .with_client_id(Some(self.client_id.clone()));
        let mut frame = BytesMut::new();
        frame.put_u32(0);
        encode_request_header_into_buffer(&mut frame, &header).map_err(Error::failed)?;
        request.encode(&mut frame, version).map_err(Error::failed)?;
        let length = u32::try_from(frame.len() - 4).map_err(Error::failed)?;
        frame[..4].copy_from_slice(&length.to_be_bytes());

        let mut answer = timeout(patience, self.send(&frame))
            .await
            .map_err(|_| Error::failed("the broker did not answer in time"))?
            .map_err(|why| Error::failed(format!("the connection to the broker failed: {why}")))?
            .freeze();
        let kind = R::Response::header_version(version);
        let header = ResponseHeader::decode(&mut answer, kind).map_err(Error::failed)?;
        if header.correlation_id != self.asked {
            return Err(Error::failed("the broker answered another request"));
        }
        R::Response::decode(&mut answer, version).map_err(Error::failed)
    }

    /// Sends `frame` and reads the frame that answers it.
    async fn send(&mut self, frame: &[u8]) -> std::io::Result<BytesMut> {
        self.stream.write_all(frame).await?;
        let length = self.stream.read_u32().await?;
        if length > LONGEST {
            return Err(std::io::Error::other("the answer is too long"));
        }
        let mut answer = BytesMut::new();
        let mut rest = (&mut self.stream).take(length.into());
        while rest.read_buf(&mut answer).await? > 0 {}
        if answer.remaining() < usize::try_from(length).unwrap_or(usize::MAX) {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        Ok(answer)
    }
}

#[cfg(test)]
mod tests;
