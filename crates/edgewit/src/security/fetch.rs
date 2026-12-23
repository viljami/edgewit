//! What identity providers publish, their keys (ADR 0173) and their metadata (ADR 0193): asked for when it is first
//! needed, and kept. While a provider is away, what it said last counts.

use std::{
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use axum::{
    body::Bytes,
    http::{HeaderMap, Method},
};
use edgewit_cluster::client::Client;
use edgewit_security::authc::{self, Address};
use tokio::{sync::Mutex, time::Instant};

use super::audit::sink::tls::{self, Verify};

/// How long an answer is used without asking again: a key that the provider took back stops working at the latest then.
pub(super) const LONGEST: Duration = Duration::from_secs(60 * 60);

/// The least time between two requests for the same thing, whatever clients send.
pub(super) const SHORTEST: Duration = Duration::from_secs(5);

/// The HTTP clients for one provider.
pub struct Fetcher {
    /// For `https://` and `http://` addresses.
    clients: (Client, Client),
    timeout: Duration,
}

impl Fetcher {
    /// # Errors
    ///
    /// See [`client_tls`].
    pub fn new(tls: &authc::Tls, timeout: Duration) -> Result<Self, String> {
        let tls = client_tls(tls)?;
        Ok(Self {
            clients: (Client::with_tls(None, Some(tls)), Client::new(None)),
            timeout,
        })
    }

    /// What is at `address`.
    ///
    /// # Errors
    ///
    /// The server does not answer, or not with a success.
    pub async fn get(&self, address: &Address) -> Result<Bytes, String> {
        let server = &address.server;
        let client = if address.https {
            &self.clients.0
        } else {
            &self.clients.1
        };
        let (path, headers) = (&address.path, HeaderMap::new());
        let reply = client.send(
            server,
            Method::GET,
            path,
            &headers,
            Bytes::new(),
            self.timeout,
        );
        let reply = reply.await.map_err(|err| format!("{server}: {err}"))?;
        if !reply.status.is_success() {
            return Err(format!("{server} answered {}", reply.status));
        }
        Ok(reply.body)
    }
}

/// The TLS client that the settings `tls` describe.
///
/// # Errors
///
/// A file that cannot be read, or client authentication without its files.
pub fn client_tls(tls: &authc::Tls) -> Result<rustls::ClientConfig, String> {
    let authorities = tls
        .pemtrustedcas_filepath
        .as_deref()
        .map(|file| (file, "pemtrustedcas_filepath"));
    let verify = if tls.verify_hostnames {
        Verify::Full
    } else {
        Verify::Chain
    };
    let identity = match (&tls.pemcert_filepath, &tls.pemkey_filepath) {
        _ if !tls.enable_ssl_client_auth => None,
        (Some(cert), Some(key)) => Some((
            (cert.as_path(), "pemcert_filepath"),
            (key.as_path(), "pemkey_filepath"),
        )),
        _ => {
            return Err(
                "enable_ssl_client_auth needs pemcert_filepath and pemkey_filepath".to_owned(),
            );
        }
    };
    tls::config(authorities.as_slice(), verify, identity)
}

/// The last answer of a provider.
pub struct Kept<T> {
    answer: Arc<RwLock<Last<T>>>,
    /// When the provider was last done with a request. Whoever asks it holds this, and the others wait.
    asked: Arc<Mutex<Option<Instant>>>,
}

/// An answer, with the time it came.
type Last<T> = Option<(Arc<T>, Instant)>;

impl<T> Default for Kept<T> {
    fn default() -> Self {
        Self {
            answer: Arc::default(),
            asked: Arc::default(),
        }
    }
}

impl<T: Send + Sync + 'static> Kept<T> {
    /// The answer, asked for with `ask` when there is none, when it is old, or when it is not `enough`; the last one when
    /// the provider does not give another. `whose` names it in the log.
    pub async fn get(
        &self,
        whose: &str,
        enough: impl Fn(&T) -> bool,
        ask: impl Future<Output = Result<T, String>> + Send + 'static,
    ) -> Option<Arc<T>> {
        if let Some(answer) = self.fresh(&enough) {
            return Some(answer);
        }
        // One request asks for all that wait here.
        let mut asked = Arc::clone(&self.asked).lock_owned().await;
        if let Some(answer) = self.fresh(&enough) {
            return Some(answer);
        }
        if asked.is_none_or(|at| at.elapsed() >= SHORTEST) {
            let (kept, whose) = (Arc::clone(&self.answer), whose.to_owned());
            // On its own, so that a client that hangs up does not end what others wait for.
            let asking = tokio::spawn(async move {
                match ask.await {
                    Ok(answer) => {
                        let answer = Some((Arc::new(answer), Instant::now()));
                        *kept.write().unwrap_or_else(PoisonError::into_inner) = answer;
                    }
                    Err(why) => {
                        tracing::warn!("{whose}: the identity provider does not answer: {why}");
                    }
                }
                // Not before: those who waited for a provider that hangs would each ask it again, one after the other.
                *asked = Some(Instant::now());
            });
            let _ = asking.await;
        }
        self.known().map(|(answer, _)| answer)
    }

    fn known(&self) -> Option<(Arc<T>, Instant)> {
        self.answer
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    fn fresh(&self, enough: impl Fn(&T) -> bool) -> Option<Arc<T>> {
        let (answer, at) = self.known()?;
        (at.elapsed() < LONGEST && enough(&answer)).then_some(answer)
    }
}
