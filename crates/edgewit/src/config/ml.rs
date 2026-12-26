//! `ml.*` (ADR 0340, 0342): whom the calls of models trust, where they never go, and the memory for models that run
//! inside Edgewit. All else is a cluster setting, as in OpenSearch.

use std::path::PathBuf;

use serde::Deserialize;

/// Where OpenSearch has its pretrained models.
const REPOSITORY: &str = "https://artifacts.opensearch.org/models/ml-models";

/// `ml.*`.
#[derive(Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Ml {
    /// Authorities, PEM, that are trusted besides the system's.
    pub ca_file: Option<PathBuf>,
    /// The hosts, addresses and networks (`10.0.0.0/8`) that no model is called at.
    pub host_deny_list: Vec<String>,
    /// The memory for models that run inside Edgewit, in MiB; none run without it.
    pub model_memory_mb: usize,
    /// The directory whose archives can be registered with a `file://` URL.
    pub model_path: Option<PathBuf>,
    /// The address that pretrained models are fetched from.
    pub model_repository: String,
}

impl Default for Ml {
    fn default() -> Self {
        Self {
            ca_file: None,
            host_deny_list: Vec::new(),
            model_memory_mb: 0,
            model_path: None,
            model_repository: REPOSITORY.to_owned(),
        }
    }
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
