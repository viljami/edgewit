//! The keys of the identity providers (ADR 0173): fetched when a token first needs them, and again when a token names a
//! key that is not among them or they are [`LONGEST`] old. While a provider is away, its last keys count.

use std::{
    collections::HashMap,
    sync::{Arc, PoisonError, RwLock},
    time::Duration,
};

use axum::{
    body::Bytes,
    http::{HeaderMap, Method},
};
use edgewit_cluster::client::Client;
use edgewit_security::{
    authc::{self, Address, Authc, KeySource},
    jwt::{Key, Token},
};
use serde_json::Value;
use tokio::{sync::Mutex, time::Instant};

use super::audit::sink::tls::{self, Verify};

/// How long keys are used without asking the provider again: a key it took back stops working at the latest then.
const LONGEST: Duration = Duration::from_secs(60 * 60);

/// The least time between two requests for the same keys, whatever tokens clients send.
const SHORTEST: Duration = Duration::from_secs(5);

/// The keys of one provider, and when they were fetched.
#[derive(Debug, Clone)]
struct Keys {
    list: Arc<Vec<Key>>,
    at: Instant,
}

/// One provider.
struct Provider {
    source: KeySource,
    /// For `https://` and `http://` addresses.
    clients: (Client, Client),
    keys: RwLock<Option<Keys>>,
    /// When it was last asked, by whom others wait for.
    asked: Mutex<Option<Instant>>,
}

/// The providers, by the name of their domain.
#[derive(Default)]
pub struct Providers(HashMap<String, Provider>);

impl Providers {
    /// The providers of the domains of `authc`.
    ///
    /// # Errors
    ///
    /// A certificate file that cannot be read.
    pub fn new(authc: &Authc) -> Result<Self, String> {
        let mut providers = HashMap::new();
        for domain in &authc.domains {
            let authc::Method::Jwt(jwt) = &domain.method else {
                continue;
            };
            let Some(source) = jwt.source() else {
                continue;
            };
            let refused = |why| format!("config.yml: authc.{}: {why}", domain.name);
            let addresses = [&source.discovery, &source.key_set];
            if addresses
                .into_iter()
                .flatten()
                .any(|address| !address.https)
            {
                tracing::warn!(
                    "config.yml: authc.{}: the keys come over http://, so anyone on the way can replace them",
                    domain.name
                );
            }
            let tls = client_tls(&source.tls).map_err(refused)?;
            let provider = Provider {
                source: source.clone(),
                clients: (Client::with_tls(None, Some(tls)), Client::new(None)),
                keys: RwLock::new(None),
                asked: Mutex::new(None),
            };
            providers.insert(domain.name.clone(), provider);
        }
        Ok(Self(providers))
    }

    /// The keys that may have signed `token`, for the domain `domain`.
    pub async fn keys(&self, domain: &str, token: &Token<'_>) -> Arc<Vec<Key>> {
        match self.0.get(domain) {
            Some(provider) => provider.keys(domain, token).await,
            None => Arc::default(),
        }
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

impl Provider {
    async fn keys(&self, domain: &str, token: &Token<'_>) -> Arc<Vec<Key>> {
        if let Some(keys) = self.fresh(token) {
            return keys;
        }
        // One request asks for all that wait here.
        let mut asked = self.asked.lock().await;
        if let Some(keys) = self.fresh(token) {
            return keys;
        }
        if asked.is_none_or(|at| at.elapsed() >= SHORTEST) {
            *asked = Some(Instant::now());
            match self.fetch().await {
                Ok(list) => {
                    let keys = Keys {
                        list: Arc::new(list),
                        at: Instant::now(),
                    };
                    *self.keys.write().unwrap_or_else(PoisonError::into_inner) = Some(keys);
                }
                Err(why) => {
                    tracing::warn!(
                        "{domain}: the keys of the identity provider are not renewed: {why}"
                    );
                }
            }
        }
        self.known().map(|keys| keys.list).unwrap_or_default()
    }

    fn known(&self) -> Option<Keys> {
        self.keys
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone()
    }

    /// The known keys, if they are recent and hold the one that `token` names.
    fn fresh(&self, token: &Token<'_>) -> Option<Arc<Vec<Key>>> {
        let keys = self.known().filter(|keys| keys.at.elapsed() < LONGEST)?;
        let holds = token.key_id.is_none() || keys.list.iter().any(|key| key.id == token.key_id);
        holds.then_some(keys.list)
    }

    /// Asks the provider for its keys.
    async fn fetch(&self) -> Result<Vec<Key>, String> {
        let named;
        let address = match (&self.source.key_set, &self.source.discovery) {
            (Some(address), _) => address,
            (None, Some(discovery)) => {
                let document = self.get(discovery).await?;
                let url = document
                    .get("jwks_uri")
                    .and_then(Value::as_str)
                    .ok_or("the discovery document names no jwks_uri")?;
                named = Address::read(url).map_err(|why| format!("jwks_uri: {why}"))?;
                if discovery.https && !named.https {
                    return Err(
                        "the discovery document names a jwks_uri without https://".to_owned()
                    );
                }
                &named
            }
            (None, None) => return Ok(Vec::new()),
        };
        let set = self.get(address).await?;
        let keys = set
            .get("keys")
            .and_then(Value::as_array)
            .ok_or("the answer is no JSON Web Key Set")?;
        Ok(keys.iter().filter_map(Key::from_jwk).collect())
    }

    async fn get(&self, address: &Address) -> Result<Value, String> {
        let server = &address.server;
        let client = if address.https {
            &self.clients.0
        } else {
            &self.clients.1
        };
        let reply = client
            .send(
                server,
                Method::GET,
                &address.path,
                &HeaderMap::new(),
                Bytes::new(),
                self.source.timeout,
            )
            .await
            .map_err(|err| format!("{server}: {err}"))?;
        if !reply.status.is_success() {
            return Err(format!("{server} answered {}", reply.status));
        }
        serde_json::from_slice(&reply.body).map_err(|err| format!("{server}: no JSON: {err}"))
    }
}

#[cfg(test)]
mod tests;
