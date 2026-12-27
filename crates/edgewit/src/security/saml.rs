//! Signing in at a SAML identity provider (ADR 0193): the request that a user without credentials is sent away with, the
//! exchange of the provider's answer for a token (`POST /_plugins/_security/api/authtoken`), and the way to sign out.

use std::{collections::HashMap, sync::Arc};

use axum::{
    body::{Body, to_bytes},
    extract::Request,
    http::Method,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_security::{
    Subject,
    authc::{
        self, Authc, Domain,
        saml::{self, Idp, Metadata, Refusal, Saml, Source},
    },
};
use serde::Deserialize;
use tokio::sync::Semaphore;

use super::{
    fetch::{Fetcher, Kept},
    methods::Methods,
    sign_in::now,
};

/// The path of the exchange, under either name of the plugin.
const EXCHANGE: [&str; 2] = [
    "/_plugins/_security/api/authtoken",
    "/_opendistro/_security/api/authtoken",
];

/// The largest answer of a provider that is read: a client needs no credentials to send one.
const LARGEST: usize = 1024 * 1024;

/// How many answers are checked at once. The largest take half a second of one core, and a refused one locks nobody out, so
/// this is all that a client without credentials can keep busy.
static CHECKS: Semaphore = Semaphore::const_new(1);

/// What is known about one provider.
enum Known {
    Always(Arc<Idp>),
    Asked(Box<Asked>),
}

struct Asked {
    place: Arc<Place>,
    idp: Kept<Idp>,
}

/// Where its metadata is.
struct Place {
    source: Source,
    fetcher: Fetcher,
}

/// The SAML providers, by the name of their domain.
#[derive(Default)]
pub struct Services(HashMap<String, Known>);

impl Services {
    /// The providers of the domains of `authc`.
    ///
    /// # Errors
    ///
    /// A certificate file that cannot be read.
    pub fn new(authc: &Authc) -> Result<Self, String> {
        let mut services = HashMap::new();
        for domain in &authc.domains {
            let authc::Method::Saml(saml) = &domain.method else {
                continue;
            };
            let known = match &saml.metadata {
                Metadata::Known(idp) => Known::Always(Arc::new(idp.clone())),
                Metadata::At(source) => {
                    if !source.address.https {
                        tracing::warn!(
                            "config.yml: authc.{}: the metadata comes over http://, so anyone on the way can replace it",
                            domain.name
                        );
                    }
                    let fetcher = Fetcher::new(&source.tls, source.timeout)
                        .map_err(|why| format!("config.yml: authc.{}: idp: {why}", domain.name))?;
                    Known::Asked(Box::new(Asked {
                        place: Arc::new(Place {
                            source: source.clone(),
                            fetcher,
                        }),
                        idp: Kept::default(),
                    }))
                }
            };
            services.insert(domain.name.clone(), known);
        }
        Ok(Self(services))
    }

    /// The provider of the domain `domain`, another than `old` if it has changed since; `None` while it was never
    /// reached.
    async fn idp(&self, domain: &str, old: Option<&Idp>) -> Option<Arc<Idp>> {
        match self.0.get(domain)? {
            Known::Always(idp) => Some(Arc::clone(idp)),
            Known::Asked(asked) => {
                let place = Arc::clone(&asked.place);
                let ask = async move {
                    let body = place.fetcher.get(&place.source.address).await?;
                    let text = std::str::from_utf8(&body).map_err(|err| err.to_string())?;
                    place.source.read(text)
                };
                asked.idp.get(domain, |idp| Some(idp) != old, ask).await
            }
        }
    }
}

/// The body of the exchange, as Dashboards sends it.
#[derive(Deserialize)]
pub struct Exchange {
    #[serde(rename = "RequestId")]
    request: Option<String>,
    #[serde(rename = "SAMLResponse")]
    response: String,
    #[serde(rename = "acsEndpoint")]
    address: Option<String>,
}

impl Exchange {
    /// Takes the exchange out of `request`, if it is one and a domain of `authc` can answer it. Nothing else sees it,
    /// audit logs included: until it expires, anyone who has it can sign in with it.
    pub async fn take(authc: &Authc, request: &mut Request) -> Option<Self> {
        let is_saml = |domain: &Domain| matches!(domain.method, authc::Method::Saml(_));
        if request.method() != Method::POST
            || !EXCHANGE.contains(&request.uri().path())
            || !authc.domains.iter().any(is_saml)
        {
            return None;
        }
        let body = std::mem::replace(request.body_mut(), Body::empty());
        let body = to_bytes(body, LARGEST).await.ok()?;
        serde_json::from_slice(&body).ok()
    }
}

impl Methods {
    /// The 401 header that sends a user to the provider of `domain`; `None` while the provider was never reached.
    pub(super) async fn saml_challenge(&self, domain: &Domain, saml: &Saml) -> Option<String> {
        let idp = self.services.idp(&domain.name, None).await?;
        Some(saml.challenge(&idp, &saml::new_id(), now()))
    }

    /// The token that `domain` gives for `exchange`; `None` when the provider's answer does not count.
    pub(super) async fn saml_token(
        &self,
        domain: &Domain,
        saml: &Saml,
        exchange: &Exchange,
    ) -> Option<String> {
        let encoded: String = exchange.response.split_whitespace().collect();
        let text = STANDARD.decode(encoded).ok();
        let text = text.and_then(|text| String::from_utf8(text).ok());
        let text = text.unwrap_or_default();
        let idp = self.services.idp(&domain.name, None).await?;
        let mut token = checked(saml, &idp, &text, exchange).await;
        if token == Err(Refusal::Key)
            && let Some(renewed) = self.services.idp(&domain.name, Some(&idp)).await
        {
            token = checked(saml, &renewed, &text, exchange).await;
        }
        let refused = |why: &str| {
            tracing::warn!(
                "{}: the answer of the identity provider does not count: {why}",
                domain.name
            );
        };
        match token {
            Ok(token) => return Some(token),
            Err(Refusal::Key) => refused("no key in its metadata signed it"),
            Err(Refusal::Why(why)) => refused(&why),
        }
        None
    }

    /// Where `subject` signs out of the provider it came from (`sso_logout_url`).
    pub(super) async fn sign_out_address(&self, subject: &Subject) -> Option<String> {
        for domain in &self.authc.domains {
            if let authc::Method::Saml(saml) = &domain.method
                && saml.knows(&subject.user)
            {
                let idp = self.services.idp(&domain.name, None).await?;
                let attributes = &subject.user.attributes;
                return saml.sign_out(&idp, attributes, &saml::new_id(), now());
            }
        }
        None
    }
}

/// The token for the answer `text` of `idp`, made where it holds up no other request.
async fn checked(
    saml: &Saml,
    idp: &Arc<Idp>,
    text: &str,
    exchange: &Exchange,
) -> Result<String, Refusal> {
    let (saml, idp, text) = (saml.clone(), Arc::clone(idp), text.to_owned());
    let (request, address) = (exchange.request.clone(), exchange.address.clone());
    let check = move || {
        let answer = saml::Answer {
            text: &text,
            request: request.as_deref(),
            address: address.as_deref(),
        };
        saml.exchange(&idp, answer, now())
    };
    let _permit = CHECKS.acquire().await;
    let token = tokio::task::spawn_blocking(check).await;
    token.unwrap_or_else(|err| Err(Refusal::Why(err.to_string())))
}

#[cfg(test)]
mod tests;
