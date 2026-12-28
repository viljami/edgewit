//! What the cluster settings allow index policies (ADR 0448): which actions, which repositories and which indices.

use std::sync::{Arc, PoisonError, RwLock};

use crate::java_regex::JavaRegex;

/// Whether policies run.
pub const ENABLED: &str = "plugins.index_state_management.enabled";
/// How many minutes pass between two steps of an index.
pub const EVERY: &str = "plugins.index_state_management.job_interval";
/// The actions that policies may have.
pub const ACTIONS: &str = "plugins.index_state_management.allow_list";
/// OpenSearch's default: all it has.
pub const DEFAULT_ACTIONS: &str = r#"["alias", "allocation", "close", "delete", "force_merge", "index_priority",
"notification", "open", "publish_field_domains", "read_only", "read_write", "replica_count", "rollup", "rollover",
"search_only", "shrink", "snapshot", "transform", "stop_replication", "convert_index_to_remote"]"#;
/// The repositories that the action `snapshot` may not write to; `*` stands for any part of a name.
pub const REPOSITORIES: &str = "plugins.index_state_management.snapshot.deny_list";
/// A regular expression for the names of the indices that get no policy.
pub const RESTRICTED: &str = "plugins.index_state_management.restricted_index_pattern";
pub const DEFAULT_RESTRICTED: &str = r"\.opendistro_security|\.kibana.*|\.opendistro-ism-config";

/// The values of the settings; `None` stands for those of the defaults.
#[derive(Debug, Default)]
pub struct Rules {
    /// The actions that are allowed, `None` for all.
    pub actions: Option<Vec<String>>,
    /// The repositories that are denied.
    pub repositories: Vec<String>,
    /// The indices that get no policy.
    pub restricted: Option<JavaRegex>,
}

/// Those of this node, as `PUT _cluster/settings` last set them. The defaults need none.
static NODE: RwLock<Option<Arc<Rules>>> = RwLock::new(None);

/// Sets this node's.
pub fn set(rules: Rules) {
    *NODE.write().unwrap_or_else(PoisonError::into_inner) = Some(Arc::new(rules));
}

/// This node's.
#[must_use]
pub fn get() -> Arc<Rules> {
    let set = NODE.read().unwrap_or_else(PoisonError::into_inner).clone();
    set.unwrap_or_default()
}

impl Rules {
    /// Whether policies may have `action`.
    #[must_use]
    pub fn allows(&self, action: &str) -> bool {
        let among = |allowed: &Vec<String>| allowed.iter().any(|one| one == action);
        self.actions.as_ref().is_none_or(among)
    }

    /// Whether the action `snapshot` may not write to `repository`.
    #[must_use]
    pub fn denies(&self, repository: &str) -> bool {
        let fits = |pattern: &String| crate::catalog::glob_matches(pattern, repository);
        self.repositories.iter().any(fits)
    }

    /// Whether the index `name` gets no policy.
    #[must_use]
    pub fn restricts(&self, name: &str) -> bool {
        match &self.restricted {
            Some(pattern) => pattern.matches(name),
            None => {
                matches!(name, ".opendistro_security" | ".opendistro-ism-config")
                    || name.starts_with(".kibana")
            }
        }
    }
}

#[cfg(test)]
mod tests;
