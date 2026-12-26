//! Fetches the archive of a model into a file: over the network from an address that was checked, or from the directory
//! `ml.model_path` of this machine.

use std::{
    fmt::Write as _,
    fs::File,
    io::{self, Write as _},
    path::{Path, PathBuf},
    time::Duration,
};

use axum::{
    body::Bytes,
    http::{HeaderMap, Method, StatusCode, Uri, header},
};
use edgewit_ml::Refusal;
use http_body_util::BodyExt as _;
use regex::Regex;
use ring::digest::{Context, SHA256};
use tokio::time::timeout;

use super::blocking;
use crate::{
    ml::Ml,
    notifications::connect::{Failure, Stream},
    outbound::exchange,
};

/// How often a server may send on to another address.
const MOST_MOVES: usize = 5;

/// How long a server may take to connect, and between two parts of its answer.
const PATIENCE: Duration = Duration::from_secs(30);

/// Where archives may come from.
#[derive(Debug)]
pub(super) struct Address {
    /// The regular expression that every address has to fit, when there is one.
    pub trusted: Option<String>,
    /// Whether it may be in a private network.
    pub is_private: bool,
    /// The directory that `file://` addresses may name.
    pub path: Option<PathBuf>,
}

fn failed(why: impl std::fmt::Display) -> Refusal {
    Refusal::bad(format!("The model cannot be fetched: {why}"))
}

impl Address {
    /// Refuses `url` unless the cluster trusts it.
    ///
    /// # Errors
    ///
    /// The expression does not fit it, or cannot be read.
    pub(super) fn check(&self, url: &str) -> Result<(), Refusal> {
        let Some(trusted) = &self.trusted else {
            return Ok(());
        };
        if Regex::new(trusted).is_ok_and(|trusted| trusted.is_match(url)) {
            return Ok(());
        }
        Err(Refusal::bad("URL can't match trusted url regex"))
    }

    /// The file that `path`, of a `file://` address, names.
    fn file(&self, path: &str) -> Result<File, Refusal> {
        let Some(root) = &self.path else {
            return Err(failed(
                "[ml.model_path] names the directory that [file://] may read, and is not set",
            ));
        };
        let whole = Path::new(path).canonicalize();
        let root = root.canonicalize().map_err(failed)?;
        // A file elsewhere is not told from one that is missing.
        match whole {
            Ok(whole) if whole.starts_with(&root) => File::open(whole).map_err(failed),
            _ => Err(failed(format!("there is no {path} in [ml.model_path]"))),
        }
    }
}

/// A file that is being written, with its size and its hash.
struct Sink {
    file: File,
    hash: Context,
    size: u64,
    most: u64,
}

impl Sink {
    fn create(to: &Path, most: u64) -> Result<Self, Refusal> {
        Ok(Self {
            file: File::create(to).map_err(failed)?,
            hash: Context::new(&SHA256),
            size: 0,
            most,
        })
    }

    fn write(&mut self, bytes: &[u8]) -> Result<(), Refusal> {
        self.size += bytes.len() as u64;
        if self.size > self.most {
            return Err(failed(format!("it has more than {} bytes", self.most)));
        }
        self.hash.update(bytes);
        self.file.write_all(bytes).map_err(failed)
    }

    fn finish(self) -> (u64, String) {
        let hash = self.hash.finish();
        let written = hash.as_ref().iter().fold(String::new(), |mut text, byte| {
            let _ = write!(text, "{byte:02x}");
            text
        });
        (self.size, written)
    }
}

fn copy(mut from: impl io::Read, mut sink: Sink) -> Result<(u64, String), Refusal> {
    let mut part = vec![0; 64 * 1024];
    loop {
        let size = from.read(&mut part).map_err(failed)?;
        if size == 0 {
            return Ok(sink.finish());
        }
        sink.write(&part[..size])?;
    }
}

impl Ml {
    /// Writes what is at `url` into the file `to`, at most `most` bytes, and gives its size and its SHA-256.
    ///
    /// # Errors
    ///
    /// It may not be fetched from there, cannot be, or is too large.
    pub(super) async fn fetch(
        &self,
        address: &Address,
        url: &str,
        to: &Path,
        most: u64,
    ) -> Result<(u64, String), Refusal> {
        address.check(url)?;
        if let Some(path) = url.strip_prefix("file://") {
            let from = address.file(path)?;
            let sink = Sink::create(to, most)?;
            return blocking(move || copy(from, sink)).await?;
        }
        let mut url: Uri = url.parse().map_err(failed)?;
        for _ in 0..=MOST_MOVES {
            let answer = self.opened(address, &url).await?;
            let status = answer.status();
            if status.is_redirection() {
                url = moved(&url, answer.headers())?;
                address.check(&url.to_string())?;
                continue;
            }
            if status != StatusCode::OK {
                return Err(failed(format!("{url} answered {status}")));
            }
            let mut sink = Sink::create(to, most)?;
            let mut body = answer.into_body();
            while let Some(part) = timeout(PATIENCE, body.frame()).await.map_err(failed)? {
                if let Ok(bytes) = part.map_err(failed)?.into_data() {
                    sink.write(&bytes)?;
                }
            }
            return Ok(sink.finish());
        }
        Err(failed("its address leads to too many others"))
    }

    /// The answer of the server at `url`.
    async fn opened(
        &self,
        address: &Address,
        url: &Uri,
    ) -> Result<axum::http::Response<hyper::body::Incoming>, Refusal> {
        let is_encrypted = match url.scheme_str() {
            Some("https") => true,
            Some("http") => false,
            _ => return Err(failed("its address has to be [https], [http] or [file]")),
        };
        let host = url.host().unwrap_or_default();
        let port = url
            .port_u16()
            .unwrap_or(if is_encrypted { 443 } else { 80 });
        let opened = self
            .connections
            .open_within(host, port, PATIENCE, address.is_private);
        let stream = opened.await.map_err(|failure| match failure {
            Failure::Private => failed(format!(
                "{host} has a private address: see [{}]",
                crate::ml::settings::PRIVATE
            )),
            Failure::Other(why) => failed(why),
        })?;
        let stream: Box<dyn Stream> = if is_encrypted {
            let encrypted = self.connections.encrypt(host, stream).await;
            Box::new(encrypted.map_err(failed)?)
        } else {
            Box::new(stream)
        };
        let answer = exchange(stream, url, Method::GET, HeaderMap::new(), Bytes::new());
        let answer = timeout(PATIENCE, answer).await.map_err(failed)?;
        answer.map_err(failed)
    }
}

/// The address that a server at `from` sends on to.
fn moved(from: &Uri, headers: &HeaderMap) -> Result<Uri, Refusal> {
    let to = headers.get(header::LOCATION);
    let to = to.and_then(|to| to.to_str().ok()).unwrap_or_default();
    if !to.starts_with('/') || to.starts_with("//") {
        return to.parse().map_err(failed);
    }
    let mut parts = from.clone().into_parts();
    parts.path_and_query = Some(to.parse().map_err(failed)?);
    Uri::from_parts(parts).map_err(failed)
}

#[cfg(test)]
mod tests;
