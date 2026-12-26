//! `ml.*` (ADR 0340): whom the calls of models trust, and where they never go. All else is a cluster setting, as in
//! OpenSearch.

use std::path::PathBuf;

use serde::Deserialize;

/// `ml.*`.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ml {
    /// Authorities, PEM, that are trusted besides the system's.
    pub ca_file: Option<PathBuf>,
    /// The hosts, addresses and networks (`10.0.0.0/8`) that no model is called at.
    pub host_deny_list: Vec<String>,
}

impl Ml {
    /// Why these settings cannot work: the key at fault and the reason.
    #[must_use]
    pub fn check(&self) -> Option<(&'static str, &'static str)> {
        super::notifications::is_wrong(&self.host_deny_list)
            .then_some(("ml.host_deny_list", super::notifications::HOSTS))
    }
}

#[cfg(test)]
mod tests;
