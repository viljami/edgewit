//! `forward.targets.<name>.*` (ADR 0129): the OpenSearch clusters that forwarding rules may send to, and how a node
//! signs in there. A rule only names a target, so no URL or password comes from the API.

use std::{collections::BTreeMap, path::Path, path::PathBuf};

use axum::http::Uri;
use serde::Deserialize;

use super::audit::Secret;

/// The variables of the targets: `EDGEWIT_FORWARD__TARGETS__<NAME>__<FIELD>`.
const PREFIX: &str = "EDGEWIT_FORWARD__TARGETS__";

const FIELDS: &[&str] = &["url", "username", "password", "password_file", "ca_file"];

/// `forward.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Forward {
    pub targets: BTreeMap<String, Target>,
}

/// One cluster rules may send to.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Target {
    /// `http://<host>:<port>` or `https://<host>:<port>`.
    pub url: String,
    pub username: Option<String>,
    pub password: Option<Secret>,
    /// A file that holds the password, read again for every request, so it can be changed while the node runs.
    pub password_file: Option<PathBuf>,
    /// The authorities the target's certificate is trusted by, PEM; the system's without it.
    pub ca_file: Option<PathBuf>,
}

impl Target {
    /// Whether the target speaks HTTPS, and its `host:port`; `None` for a URL that is not just that.
    #[must_use]
    pub fn address(&self) -> Option<(bool, String)> {
        let uri: Uri = self.url.parse().ok()?;
        let https = match uri.scheme_str()? {
            "https" => true,
            "http" => false,
            _ => return None,
        };
        let authority = uri.authority()?;
        let bare = uri.query().is_none() && uri.path() == "/" && !authority.as_str().contains('@');
        let port = authority.port_u16().unwrap_or(if https { 443 } else { 80 });
        bare.then(|| (https, format!("{}:{port}", authority.host())))
    }

    /// Why this target cannot work: the field at fault and the reason, which never holds a value.
    fn check(&self, data_dir: &Path) -> Option<(&'static str, &'static str)> {
        let Some((https, _)) = self.address() else {
            return Some((
                "url",
                "must be http://<host>:<port> or https://<host>:<port>, with no credentials, path or query",
            ));
        };
        if self.password.is_some() && self.password_file.is_some() {
            return Some(("password_file", "and password cannot both be set"));
        }
        let password = self.password.is_some() || self.password_file.is_some();
        if password != self.username.is_some() {
            return Some(("username", "and a password are set together"));
        }
        if self
            .password_file
            .as_ref()
            .is_some_and(|file| file.starts_with(data_dir))
        {
            return Some(("password_file", "must be outside data_dir"));
        }
        if self.ca_file.is_some() && !https {
            return Some(("ca_file", "needs an https:// url"));
        }
        None
    }
}

impl Forward {
    /// Why the targets cannot work: the key at fault and the reason.
    #[must_use]
    pub fn check(&self, data_dir: &Path) -> Option<(String, String)> {
        self.targets.iter().find_map(|(name, target)| {
            if !valid_name(name) {
                let reason = "a target's name is lowercase letters, digits, _ and -".to_owned();
                return Some((format!("forward.targets.{name}"), reason));
            }
            let (field, reason) = target.check(data_dir)?;
            Some((format!("forward.targets.{name}.{field}"), reason.to_owned()))
        })
    }
}

/// Whether `name` can name a target or a rule.
pub(crate) fn valid_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
}

/// The dotted key the variable `var` sets: `EDGEWIT_FORWARD__TARGETS__CENTRAL__URL` is `forward.targets.central.url`.
pub(super) fn key(var: &str) -> Option<String> {
    let (name, field) = var.strip_prefix(PREFIX)?.rsplit_once("__")?;
    let (name, field) = (name.to_lowercase(), field.to_lowercase());
    (valid_name(&name) && FIELDS.contains(&field.as_str()))
        .then(|| format!("forward.targets.{name}.{field}"))
}

#[cfg(test)]
mod tests;
