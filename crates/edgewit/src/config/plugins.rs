//! `plugins.*` (ADR 0051): sidecar plugins. Each sidecar is a separate process that owns the paths under
//! `/_plugins/<name>`; Edgewit checks the caller's permissions and forwards those requests to it.

#[cfg(test)]
mod tests;

use axum::http::Uri;
use serde::Deserialize;

/// The `_plugins/<name>` paths Edgewit serves itself; no sidecar may take them.
const BUILT_IN: &[&str] = &[
    "_security",
    "_sql",
    "_ppl",
    "_ism",
    "_rollup",
    "_transform",
    "_sm",
    "_ml",
    "_asynchronous_search",
];

/// `plugins.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Plugins {
    /// `plugins.sidecars`: `<name>=http://<host>:<port>` per sidecar, such as `_alerting=http://alerting:9300`.
    pub sidecars: Vec<String>,
    /// `plugins.timeout_secs`: how long a sidecar has to start its answer.
    pub timeout_secs: u64,
}

impl Default for Plugins {
    fn default() -> Self {
        Self {
            sidecars: Vec::new(),
            timeout_secs: 60,
        }
    }
}

/// One sidecar: the `_plugins/<name>` it owns and where it listens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sidecar {
    pub name: String,
    /// `http://<host>:<port>`, without a path.
    pub url: String,
}

impl Plugins {
    /// The sidecars, checked.
    ///
    /// # Errors
    ///
    /// The reason an entry is refused. It names the entry's position or its name, never its URL, which could hold
    /// credentials put there by mistake.
    pub fn parsed(&self) -> Result<Vec<Sidecar>, String> {
        let mut sidecars: Vec<Sidecar> = Vec::new();
        for (position, entry) in self.sidecars.iter().enumerate() {
            let sidecar = parse(position + 1, entry)?;
            if sidecars.iter().any(|known| known.name == sidecar.name) {
                return Err(format!("sidecar [{}] is listed twice", sidecar.name));
            }
            sidecars.push(sidecar);
        }
        Ok(sidecars)
    }
}

/// The sidecar `entry`, the `position`th in the list (from 1).
fn parse(position: usize, entry: &str) -> Result<Sidecar, String> {
    let Some((name, url)) = entry.split_once('=') else {
        return Err(format!(
            "entry {position} must be <name>=http://<host>:<port>"
        ));
    };
    let (name, url) = (name.trim(), url.trim());
    if !valid_name(name) {
        return Err(format!(
            "entry {position}: the name must be _ and then lowercase letters, digits, _ or -, such as _alerting"
        ));
    }
    if BUILT_IN.contains(&name) {
        return Err(format!(
            "sidecar [{name}]: _plugins/{name} is served by Edgewit itself"
        ));
    }
    let url = base_url(url).ok_or_else(|| {
        format!(
            "sidecar [{name}]: the URL must be http://<host>:<port>, with no credentials, path or query \
             (https is not supported yet)"
        )
    })?;
    Ok(Sidecar {
        name: name.to_owned(),
        url,
    })
}

fn valid_name(name: &str) -> bool {
    name.strip_prefix('_').is_some_and(|rest| {
        !rest.is_empty()
            && rest
                .bytes()
                .all(|byte| matches!(byte, b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-'))
    })
}

/// `url` as `http://<authority>`, if it is a plain HTTP URL with a host and nothing after it but `/`.
fn base_url(url: &str) -> Option<String> {
    let uri: Uri = url.parse().ok()?;
    let authority = uri.authority()?;
    let plain = uri.scheme_str() == Some("http")
        && !authority.as_str().contains('@')
        && !authority.host().is_empty()
        && matches!(uri.path(), "" | "/")
        && uri.query().is_none()
        && !url.ends_with('?');
    plain.then(|| format!("http://{authority}"))
}
