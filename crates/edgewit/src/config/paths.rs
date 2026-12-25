//! `path.*`: directories of the node.

use std::path::PathBuf;

use edgewit_core::analysis::dictionaries;
use serde::Deserialize;

use super::Config;

impl Config {
    /// Where the files are that analyzers read.
    #[must_use]
    pub fn analysis_dir(&self) -> PathBuf {
        let given = self.path.analysis.clone();
        given.unwrap_or_else(|| self.data_dir.join(dictionaries::DIR))
    }
}

/// `path.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Paths {
    /// `path.analysis`: the directory with the files that analyzers read, `hunspell/<locale>` in it (ADR 0267);
    /// `analysis` in the data directory by default.
    pub analysis: Option<PathBuf>,
    /// `path.repo`: the directories snapshot repositories may live in (ADR 0025). None by default, so no
    /// repository can be registered until it is set, as in OpenSearch.
    pub repo: Vec<PathBuf>,
}

#[cfg(test)]
mod tests;
