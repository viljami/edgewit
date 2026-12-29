//! The stored security files in force (ADR 0099): saving a change, and following those of another node.

use serde::Serialize;

use axum::response::Response;
use edgewit_security::rest::Reply;

use super::{Layer, api::reply};

impl Layer {
    /// Saves `bytes` as the stored security file `file`: with `local` on a single node, through the cluster state on
    /// every node of a cluster (ADR 0099). Then every node puts it in force.
    ///
    /// # Errors
    ///
    /// The file cannot be written, or the cluster does not take it.
    pub async fn persist(
        &self,
        file: &str,
        bytes: Vec<u8>,
        local: impl FnOnce(&[u8]) -> std::io::Result<()>,
    ) -> std::io::Result<()> {
        match self.cluster.get() {
            Some(context) => crate::cluster::shared::send(context, file, bytes).await,
            None => local(&bytes),
        }
    }

    /// Saves `config` as the stored security file `file`.
    ///
    /// # Errors
    ///
    /// The answer to the client: a 500 with the reason.
    pub(super) async fn save<T: Serialize>(&self, file: &str, config: &T) -> Result<(), Response> {
        let saved = match serde_json::to_vec_pretty(config) {
            Ok(bytes) => {
                let local = |bytes: &[u8]| self.store.write(file, bytes);
                self.persist(file, bytes, local).await
            }
            Err(err) => Err(err.into()),
        };
        saved.map_err(|err| {
            tracing::error!("cannot save the security file {file}: {err}");
            reply(&Reply::internal(&format!("Error {err}")))
        })
    }

    /// Puts the stored security files in force again, once the cluster changed them (ADR 0099). A file that cannot be
    /// read leaves the configuration as it was.
    pub fn reload(&self) {
        match self.store.stored() {
            Ok(Some(config)) => self.security.replace(config),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the security configuration: {err}"),
        }
        match self.store.stored_audit() {
            Ok(Some(config)) => self.auditor.replace(config),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the audit configuration: {err}"),
        }
        match self.store.stored_allowlist() {
            Ok(Some(list)) => self.allowlist.replace(list),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the allowlist: {err}"),
        }
        if self.nodes.is_changeable {
            match self.store.stored_nodes_dn() {
                Ok(Some(entries)) => self.nodes.replace(entries),
                Ok(None) => {}
                Err(err) => tracing::error!("cannot reload the nodes that may join: {err}"),
            }
        }
        match self.store.stored_tenancy() {
            Ok(Some(changes)) => self.dashboards.replace(changes),
            Ok(None) => {}
            Err(err) => tracing::error!("cannot reload the Dashboards settings: {err}"),
        }
        self.reload_methods();
        if let Err(err) = self.tokens.reload() {
            tracing::error!("cannot reload the API keys: {err}");
        }
        self.forget();
    }

    /// Forgets who signed in, and the roles directories gave them.
    pub(super) fn forget(&self) {
        self.security.forget();
        self.methods().directories.forget();
    }
}
