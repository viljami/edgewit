//! `datasources.*` (ADR 0513): whom the requests to data sources trust. All else is a cluster setting, as in OpenSearch.

use std::path::PathBuf;

use serde::Deserialize;

/// `datasources.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Datasources {
    /// Authorities, PEM, that are trusted besides the system's.
    pub ca_file: Option<PathBuf>,
}

#[cfg(test)]
mod tests;
