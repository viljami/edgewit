//! Which nodes this one answers on the transport (ADR 0474): those with a certificate of the authority, or only those of
//! them that `security.nodes_dn` and `api/nodesdn` name.

use std::{
    collections::BTreeSet,
    sync::{Arc, Mutex, PoisonError},
};

use axum::{
    extract::{Extension, Request, State},
    middleware::Next,
    response::{IntoResponse, Response},
};
use edgewit_security::{
    certificate::Certificate,
    nodes_dn::{Names, NodesDn},
};

use super::renew::Identity;
use crate::{config::security::Security, error::OpenSearchError, security::in_force::InForce};

/// How many refused names are remembered, so that each is logged once.
const REMEMBERED: usize = 100;

/// The nodes that are answered.
#[derive(Debug, Default)]
pub struct Nodes {
    /// `security.nodes_dn`.
    pub fixed: Vec<String>,
    /// `security.nodes_dn_dynamic_config_enabled`: whether the REST API may add others.
    pub is_changeable: bool,
    entries: InForce<NodesDn>,
    names: InForce<Names>,
    refused: Mutex<BTreeSet<String>>,
}

impl Nodes {
    #[must_use]
    pub fn new(security: &Security, entries: NodesDn) -> Self {
        let nodes = Self {
            fixed: security.nodes_dn.clone(),
            is_changeable: security.nodes_dn_dynamic_config_enabled,
            ..Self::default()
        };
        nodes.replace(entries);
        nodes
    }

    /// What the REST API holds.
    #[must_use]
    pub fn entries(&self) -> Arc<NodesDn> {
        self.entries.get()
    }

    /// Answers the nodes that `entries` name, and those of the configuration.
    pub fn replace(&self, entries: NodesDn) {
        let changed = entries.values().flat_map(|entry| &entry.nodes_dn);
        self.names
            .replace(Names::new(self.fixed.iter().chain(changed)));
        self.entries.replace(entries);
        self.refused
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clear();
    }

    /// Whether only some certificates of the authority count.
    fn are_named(&self) -> bool {
        self.is_changeable || !self.fixed.is_empty()
    }

    /// Checks that the other nodes, with the same names, will answer this one, which shows `identity`.
    ///
    /// # Errors
    ///
    /// The names lack that of the certificate.
    pub fn check_own(&self, identity: &Identity) -> Result<(), String> {
        let details = identity.details();
        let own = details.first().map_or("", |own| own.subject_dn.as_str());
        if !self.are_named() || self.names.get().has(own) {
            return Ok(());
        }
        Err(format!(
            "security.nodes_dn does not name this node, whose certificate is for [{own}]"
        ))
    }

    /// The refusal of a node that showed `certificate`, if it is not to be answered.
    fn refusal(&self, certificate: Option<&Certificate>) -> Option<OpenSearchError> {
        if !self.are_named() {
            return None;
        }
        let name = certificate.map_or("", |shown| shown.principal.as_str());
        if self.names.get().has(name) {
            return None;
        }
        let why = format!("the certificate of [{name}] is not of a node in security.nodes_dn");
        let mut refused = self.refused.lock().unwrap_or_else(PoisonError::into_inner);
        if refused.len() < REMEMBERED && refused.insert(name.to_owned()) {
            tracing::warn!("a node is refused: {why}");
        }
        Some(OpenSearchError::security(why))
    }
}

/// Answers a request on the transport only if `nodes` has who sent it.
pub async fn check(
    State(nodes): State<Arc<Nodes>>,
    certificate: Option<Extension<Arc<Certificate>>>,
    request: Request,
    next: Next,
) -> Response {
    let shown = certificate.as_ref().map(|Extension(shown)| shown.as_ref());
    match nodes.refusal(shown) {
        Some(refused) => refused.into_response(),
        None => next.run(request).await,
    }
}

#[cfg(test)]
mod tests;
