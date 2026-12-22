//! `reindex.*` (ADR 0136), named as in OpenSearch: the clusters `_reindex` may read from.

use std::path::PathBuf;

use serde::Deserialize;

const ALLOWLIST: &str = "reindex.remote.allowlist";

/// `reindex.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Reindex {
    pub remote: Remote,
    pub ssl: Ssl,
}

/// `reindex.remote.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Remote {
    /// The `host:port` patterns, with `*` wildcards, that `source.remote.host` may match. None by default, so no
    /// request makes this node open a connection.
    pub allowlist: Vec<String>,
}

/// `reindex.ssl.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ssl {
    /// PEM files with the authorities a remote's certificate is trusted by; the system's without them.
    pub certificate_authorities: Vec<PathBuf>,
}

impl Reindex {
    /// The key and reason when a value is refused: OpenSearch refuses to start with a list that allows every address.
    pub(super) fn check(&self) -> Option<(&'static str, &'static str)> {
        let patterns = &self.remote.allowlist;
        if patterns
            .iter()
            .any(|pattern| pattern.chars().all(|c| matches!(c, '*' | ':')))
        {
            return Some((
                ALLOWLIST,
                "allows every address, so a user could make this node connect anywhere",
            ));
        }
        None
    }
}

#[cfg(test)]
mod tests;
