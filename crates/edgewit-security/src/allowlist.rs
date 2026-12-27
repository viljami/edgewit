//! The allowlist (ADR 0420): when it is on, only the requests it names are answered. It is `allowlist.yml` (`_meta: {type:
//! allowlist, config_version: 2}` and `config:`) and the body of `api/allowlist`, with the plugin's fields and defaults
//! (`AllowlistingSettings`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::files::{LoadError, single};

/// The file in `security.config_dir`, and its `_meta.type`.
pub const FILE: &str = "allowlist.yml";
const META_TYPE: &str = "allowlist";

/// The methods an allowlist may name, as the plugin's `HttpRequestMethods`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Method {
    Connect,
    Delete,
    Get,
    Head,
    Options,
    Patch,
    Post,
    Put,
    Trace,
}

impl Method {
    fn name(self) -> &'static str {
        match self {
            Self::Connect => "CONNECT",
            Self::Delete => "DELETE",
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Options => "OPTIONS",
            Self::Patch => "PATCH",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Trace => "TRACE",
        }
    }
}

/// `config` of `allowlist.yml`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Allowlist {
    pub enabled: bool,
    /// The methods allowed on each path.
    pub requests: BTreeMap<String, Vec<Method>>,
}

impl Allowlist {
    /// The one OpenSearch ships, in force without a file: off.
    #[must_use]
    pub fn shipped() -> Self {
        let read = |path: &str| (path.to_owned(), vec![Method::Get]);
        Self {
            enabled: false,
            requests: ["/_cat/nodes", "/_cluster/settings"].map(read).into(),
        }
    }

    /// Whether a request with `method` to the decoded `path` is answered. A slash at the end makes no difference, neither
    /// in the request nor in the list.
    #[must_use]
    pub fn allows(&self, method: &str, path: &str) -> bool {
        if !self.enabled {
            return true;
        }
        let bare = path.strip_suffix('/').unwrap_or(path);
        [bare, &format!("{bare}/")].into_iter().any(|path| {
            let methods = self.requests.get(path).into_iter().flatten();
            methods.into_iter().any(|allowed| allowed.name() == method)
        })
    }
}

/// Parses `allowlist.yml`.
///
/// # Errors
///
/// Text that is not YAML, a missing or wrong `_meta`, an unknown field or method.
pub fn parse(text: &str) -> Result<Allowlist, LoadError> {
    let config = single(FILE, META_TYPE, text)?;
    from_value(config).map_err(|err| LoadError(format!("{FILE}: config: {err}")))
}

/// Reads the allowlist from JSON, as the REST API and the stored file hold it. `null` is an empty one that is off.
///
/// # Errors
///
/// An unknown field or method, or a field of the wrong type.
pub fn from_value(value: Value) -> Result<Allowlist, String> {
    if value.is_null() {
        return Ok(Allowlist::default());
    }
    serde_json::from_value(value).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests;
