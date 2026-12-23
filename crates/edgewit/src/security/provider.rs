//! The keys of the identity providers (ADR 0173): fetched when a token first needs them, and again when a token names a
//! key that is not among them or they are old ([`super::fetch`]).

use std::{collections::HashMap, sync::Arc};

use edgewit_security::{
    authc::{self, Address, Authc, KeySource},
    jwt::{Key, Token},
};
use serde_json::Value;

use super::fetch::{Fetcher, Kept};

/// One provider.
struct Provider {
    place: Arc<Place>,
    keys: Kept<Vec<Key>>,
}

/// Where its keys are.
struct Place {
    source: KeySource,
    fetcher: Fetcher,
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
            let provider = Provider {
                place: Arc::new(Place {
                    source: source.clone(),
                    fetcher: Fetcher::new(&source.tls, source.timeout).map_err(refused)?,
                }),
                keys: Kept::default(),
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

impl Provider {
    async fn keys(&self, domain: &str, token: &Token<'_>) -> Arc<Vec<Key>> {
        let holds = |keys: &Vec<Key>| {
            token.key_id.is_none() || keys.iter().any(|key| key.id == token.key_id)
        };
        let place = Arc::clone(&self.place);
        let ask = async move { place.fetch().await };
        self.keys.get(domain, holds, ask).await.unwrap_or_default()
    }
}

impl Place {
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
        let body = self.fetcher.get(address).await?;
        serde_json::from_slice(&body).map_err(|err| format!("{}: no JSON: {err}", address.server))
    }
}

#[cfg(test)]
mod tests;
