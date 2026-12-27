//! Reads manifests and databases from where they are, over the network. An address in a network of the deny list is not
//! asked, and nobody is followed to another address.

use std::io::{self, BufRead, Read};

use super::database::{Manifest, Table};
use axum::{
    body::Bytes,
    http::{StatusCode, Uri, header},
};
use http_body_util::{BodyExt as _, Limited};
use hyper::body::Incoming;
use tokio::{sync::mpsc, time::timeout};

use super::settings;
use crate::{
    cluster_settings::Store,
    error::OpenSearchError,
    notifications::connect::{Connector, Failure},
    outbound,
};

/// The most bytes of a manifest.
const MOST: usize = 8 * 1024;

/// How many parts of a database wait to be read.
const WAITING: usize = 16;

/// `url` as an address that can be asked.
fn address(url: &str) -> Result<Uri, &'static str> {
    let malformed = "URL provided in the datasource endpoint is malformed";
    let address: Uri = url.parse().map_err(|_| malformed)?;
    match address.scheme_str() {
        None => Err("URI is not absolute"),
        Some("http" | "https") if address.host().is_some_and(|host| !host.is_empty()) => {
            Ok(address)
        }
        Some(_) => Err(malformed),
    }
}

fn connector(settings: &Store) -> Result<Connector, String> {
    Connector::of(settings::ENDPOINT, &settings::denied(settings), None)
}

fn blocked() -> String {
    format!(
        "given endpoint is blocked by deny list in cluster setting {}",
        settings::DENIED
    )
}

/// Checks that the manifest at `endpoint` may be read, without asking for it.
///
/// # Errors
///
/// It is no address, its host is unknown, or it is in a network of the deny list.
pub(super) async fn check(settings: &Store, endpoint: &str) -> Result<(), OpenSearchError> {
    let refused = |why: String| OpenSearchError::illegal_argument(why);
    let address = address(endpoint).map_err(OpenSearchError::illegal_argument)?;
    let found = connector(settings).map_err(refused)?;
    let host = address.host().unwrap_or_default();
    let found = found.find(host, 0, settings::patience(settings)).await;
    found.map(|_| ()).map_err(|failure| match failure {
        Failure::Denied(_) => refused(blocked()),
        _ => refused("host provided in the datasource endpoint is unknown".to_owned()),
    })
}

/// The answer of the server at `url`.
async fn get(settings: &Store, url: &str) -> Result<Incoming, String> {
    let address = address(url)?;
    let patience = settings::patience(settings);
    let answer = outbound::get(&connector(settings)?, &address, patience, true).await;
    let answer = answer.map_err(|failure| match failure {
        Failure::Denied(_) => blocked(),
        failure => failure.why(),
    })?;
    let status = answer.status();
    if status.is_redirection() {
        let to = answer.headers().get(header::LOCATION);
        let to = to.and_then(|to| to.to_str().ok()).unwrap_or("unknown");
        return Err(format!(
            "HTTP redirects are not allowed. URL [{url}] attempted to redirect to [{to}] with status code [{}]",
            status.as_u16()
        ));
    }
    if status != StatusCode::OK {
        return Err(format!("{url} answered {status}"));
    }
    Ok(answer.into_body())
}

/// The manifest at `endpoint`.
///
/// # Errors
///
/// It cannot be fetched or read.
pub(super) async fn manifest(settings: &Store, endpoint: &str) -> Result<Manifest, String> {
    let body = Limited::new(get(settings, endpoint).await?, MOST).collect();
    let body = timeout(settings::patience(settings), body).await;
    let body = body.map_err(|_| format!("{endpoint} did not answer in time"))?;
    Manifest::parse(&body.map_err(|err| err.to_string())?.to_bytes())
}

/// Checks that `url`, out of a manifest, is an address.
///
/// # Errors
///
/// It is none.
pub(super) fn check_database(url: &str) -> Result<(), OpenSearchError> {
    let wrong = "Invalid URL format is provided for url field in the manifest file";
    address(url).map_err(|_| OpenSearchError::illegal_argument(wrong))?;
    Ok(())
}

/// What `read` makes of the database of `manifest`, whose lines it gets while they come.
///
/// # Errors
///
/// Those of `read`, or the database cannot be fetched.
pub(super) async fn database<T: Send + 'static>(
    settings: &Store,
    manifest: &Manifest,
    read: impl FnOnce(Table<'_>) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    let mut body = get(settings, &manifest.url).await?;
    let patience = settings::patience(settings);
    let (parts, waiting) = mpsc::channel(WAITING);
    // Ends with the body, or when nobody reads any more.
    tokio::spawn(async move {
        loop {
            let part = match timeout(patience, body.frame()).await {
                Ok(None) => return,
                Ok(Some(Ok(part))) => match part.into_data() {
                    Ok(bytes) => Ok(bytes),
                    Err(_) => continue,
                },
                Ok(Some(Err(err))) => Err(io::Error::other(err)),
                Err(late) => Err(late.into()),
            };
            let is_last = part.is_err();
            if parts.send(part).await.is_err() || is_last {
                return;
            }
        }
    });
    let manifest = manifest.clone();
    let reading = move || {
        let parts = Parts {
            waiting,
            now: Bytes::new(),
        };
        read(Table::open(parts, &manifest)?)
    };
    let read = tokio::task::spawn_blocking(reading).await;
    read.map_err(|err| err.to_string())?
}

/// The parts of a body, for a thread that may wait for them.
struct Parts {
    waiting: mpsc::Receiver<io::Result<Bytes>>,
    now: Bytes,
}

impl BufRead for Parts {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        while self.now.is_empty() {
            match self.waiting.blocking_recv() {
                Some(part) => self.now = part?,
                None => break,
            }
        }
        Ok(&self.now)
    }

    fn consume(&mut self, amount: usize) {
        drop(self.now.split_to(amount));
    }
}

impl Read for Parts {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let count = self.fill_buf()?.read(into)?;
        self.consume(count);
        Ok(count)
    }
}
