//! Where the keys of an identity provider come from: its JSON Web Key Set, by its own address (`jwks_uri`) or found with
//! the discovery document of `OpenID` Connect (`openid_connect_url`).

use std::{
    path::{Path, PathBuf},
    time::Duration,
};

use serde::Deserialize;

/// OpenSearch's `idp_request_timeout_ms`.
const TIMEOUT: Duration = Duration::from_secs(5);

/// An address of the provider, taken apart.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Address {
    pub https: bool,
    /// `host:port`.
    pub server: String,
    /// The path and query.
    pub path: String,
}

impl Address {
    /// The parts of `url`.
    ///
    /// # Errors
    ///
    /// It is no HTTP address, or holds a user name or a password.
    pub fn read(url: &str) -> Result<Self, String> {
        let wrong = || format!("[{url}] is not an http:// or https:// address");
        let (https, rest) = if let Some(rest) = url.strip_prefix("https://") {
            (true, rest)
        } else {
            (false, url.strip_prefix("http://").ok_or_else(wrong)?)
        };
        let at = rest.find(['/', '?', '#']).unwrap_or(rest.len());
        let (server, path) = rest.split_at(at);
        let path = path.split('#').next().unwrap_or_default();
        if server.is_empty() || server.ends_with(':') || url.contains(char::is_whitespace) {
            return Err(wrong());
        }
        if server.contains('@') {
            return Err("an address must not hold a user name or a password".to_owned());
        }
        // An IPv6 address has colons of its own, inside brackets.
        let has_port = server
            .rsplit_once(':')
            .is_some_and(|(_, port)| port.bytes().all(|b| b.is_ascii_digit()));
        let server = match (has_port, https) {
            (true, _) => server.to_owned(),
            (false, true) => format!("{server}:443"),
            (false, false) => format!("{server}:80"),
        };
        let path = if path.starts_with('/') {
            path.to_owned()
        } else {
            format!("/{path}")
        };
        Ok(Self {
            https,
            server,
            path,
        })
    }
}

/// How the connection to a server is secured, with the names the security plugin gives these settings.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Tls {
    pub enable_ssl: bool,
    pub verify_hostnames: bool,
    pub pemtrustedcas_filepath: Option<PathBuf>,
    pub enable_ssl_client_auth: bool,
    pub pemcert_filepath: Option<PathBuf>,
    pub pemkey_filepath: Option<PathBuf>,
}

impl Default for Tls {
    fn default() -> Self {
        Self {
            enable_ssl: false,
            verify_hostnames: true,
            pemtrustedcas_filepath: None,
            enable_ssl_client_auth: false,
            pemcert_filepath: None,
            pemkey_filepath: None,
        }
    }
}

impl Tls {
    /// Makes the relative paths start in `dir`, as the security plugin does with its configuration directory.
    pub fn start_in(&mut self, dir: &Path) {
        for path in [
            &mut self.pemtrustedcas_filepath,
            &mut self.pemcert_filepath,
            &mut self.pemkey_filepath,
        ]
        .into_iter()
        .flatten()
        {
            *path = dir.join(&*path);
        }
    }
}

/// The key set of a provider, and how to reach it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeySource {
    /// `openid_connect_url`: the discovery document, which names the key set.
    pub discovery: Option<Address>,
    /// `jwks_uri`: the key set itself. It counts more than the discovery document.
    pub key_set: Option<Address>,
    pub tls: Tls,
    pub timeout: Duration,
}

impl KeySource {
    /// The source that the settings name; `None` when they name none.
    ///
    /// # Errors
    ///
    /// An address that cannot be used.
    pub fn new(
        discovery: Option<&str>,
        key_set: Option<&str>,
        tls: Tls,
        timeout_ms: Option<u64>,
    ) -> Result<Option<Self>, String> {
        if discovery.is_none() && key_set.is_none() {
            return Ok(None);
        }
        let read = |url: Option<&str>| url.map(Address::read).transpose();
        Ok(Some(Self {
            discovery: read(discovery).map_err(|why| format!("openid_connect_url: {why}"))?,
            key_set: read(key_set).map_err(|why| format!("jwks_uri: {why}"))?,
            tls,
            timeout: timeout_ms.map_or(TIMEOUT, Duration::from_millis),
        }))
    }
}

#[cfg(test)]
mod tests;
