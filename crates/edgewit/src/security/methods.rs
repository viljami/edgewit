//! How users sign in, with all it takes (ADR 0422): read from `config.yml`, or from what the REST API made of it, and
//! replaced as one while requests use it.

use std::{
    path::{Path, PathBuf},
    sync::Arc,
};

use edgewit_security::{
    authc::{self, Authc},
    kerberos::Acceptor,
};
use serde_json::{Map, Value};

use super::{
    Layer, directory, negotiate, provider, saml,
    store::{SIGN_IN_FILE, Store},
};
use crate::{config::security::Kerberos, tls};

/// The settings of this node that ways to sign in need.
#[derive(Default, Clone)]
pub struct Place {
    /// `security.config_dir`, where relative paths start.
    pub config_dir: Option<PathBuf>,
    pub kerberos: Kerberos,
    /// Whether `tls.client_ca_file` is set.
    pub has_client_authority: bool,
}

/// The domains to try, and what they work with.
#[derive(Default)]
pub struct Methods {
    /// The domains of `config.yml` (ADR 0172).
    pub authc: Authc,
    /// The keys of the identity providers among them (ADR 0173).
    pub(super) providers: provider::Providers,
    /// The directories among them (ADR 0192).
    pub(super) directories: directory::Directories,
    /// The SAML identity providers among them (ADR 0193).
    pub(super) services: saml::Services,
    /// This service in Kerberos (ADR 0313).
    pub(super) acceptor: Option<Acceptor>,
}

impl Methods {
    /// The ways to sign in of `authc` on the node at `place`. No provider or directory is asked yet.
    ///
    /// # Errors
    ///
    /// A certificate, a key or a keytab that is not configured or cannot be used.
    pub fn new(authc: Authc, place: &Place) -> Result<Self, String> {
        tls::check_clients(place.has_client_authority, &authc)?;
        Ok(Self {
            acceptor: negotiate::acceptor(&authc, &place.kerberos)?,
            providers: provider::Providers::new(&authc)?,
            services: saml::Services::new(&authc)?,
            directories: directory::Directories::new(&authc)?,
            authc,
        })
    }

    /// The ways to sign in to start with: those that the REST API made and `store` has, or those of `config.yml`, and
    /// without that file HTTP Basic with internal users.
    ///
    /// # Errors
    ///
    /// A file that cannot be read, or see [`Methods::stored`].
    pub fn load(store: &Store, place: &Place) -> Result<Self, String> {
        let file = SIGN_IN_FILE;
        if let Some(dynamic) = store
            .stored_sign_in()
            .map_err(|err| format!("{file}: {err}"))?
        {
            tracing::info!("users sign in as the REST API says ({file}), not as config.yml does");
            return Self::stored(dynamic, place).map_err(|err| {
                format!(
                    "{file}: {err}; without this file in data_dir/_security, config.yml is read"
                )
            });
        }
        let variables = |name: &str| std::env::var(name).ok();
        let authc = match &place.config_dir {
            Some(dir) => authc::read(dir, &variables).map_err(|err| err.to_string())?,
            None => Authc::default(),
        };
        if !authc.unread.is_empty() {
            tracing::warn!(
                "config.yml: {:?} have no effect here: Edgewit reads them from its own security.* settings",
                authc.unread
            );
        }
        Self::new(authc, place)
    }

    /// The ways to sign in of the stored section `dynamic`.
    ///
    /// # Errors
    ///
    /// It asks for something Edgewit does not have, or see [`Methods::new`].
    pub fn stored(dynamic: Map<String, Value>, place: &Place) -> Result<Self, String> {
        let variables = |name: &str| std::env::var(name).ok();
        let dir = place.config_dir.as_deref().unwrap_or(Path::new(""));
        Self::new(authc::from_dynamic(dynamic, dir, &variables)?, place)
    }
}

impl Layer {
    /// Has users sign in as the stored file says, once the cluster changed it. What was fetched from providers is kept if
    /// it says the same as before.
    pub(super) fn reload_methods(&self) {
        let dynamic = match self.store.stored_sign_in() {
            Ok(Some(dynamic)) if dynamic != self.methods.get().authc.given.0 => dynamic,
            Ok(_) => return,
            Err(err) => {
                tracing::error!("cannot reload {SIGN_IN_FILE}: {err}");
                return;
            }
        };
        match Methods::stored(dynamic, &self.place) {
            Ok(methods) => self.methods.replace(methods),
            Err(err) => {
                tracing::error!(
                    "cannot use {SIGN_IN_FILE} on this node, users sign in as before: {err}"
                );
            }
        }
    }

    /// The ways to sign in that are in force.
    pub(super) fn methods(&self) -> Arc<Methods> {
        self.methods.get()
    }
}

#[cfg(test)]
mod tests;
