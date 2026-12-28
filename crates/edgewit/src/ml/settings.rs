//! The cluster settings of the ML Commons plugin that Edgewit has: `plugins.ml_commons.*`.

use std::sync::{Mutex, PoisonError};

use edgewit_ml::Refusal;
use regex::RegexSet;
use serde_json::Value;

use crate::{cluster_settings::Store, error::OpenSearchError};

/// The URLs that connectors may have, as regular expressions.
pub const TRUSTED: &str = "plugins.ml_commons.trusted_connector_endpoints_regex";

/// Whether models may be called in private networks.
pub const PRIVATE: &str = "plugins.ml_commons.connector.private_ip_enabled";

/// Whether a call deploys a model that is not deployed.
pub const AUTO_DEPLOY: &str = "plugins.ml_commons.model_auto_deploy.enable";

/// Whether models may be called over the network at all.
pub const REMOTE: &str = "plugins.ml_commons.remote_inference.enabled";

/// Whether models have controllers, which limit how often each user calls them (ADR 0373).
pub const CONTROLLERS: &str = "plugins.ml_commons.controller_enabled";

/// Whether the cluster keeps conversations, and whether models answer questions out of the hits of a search (ADR 0350).
pub const CONVERSATIONS: &str = "plugins.ml_commons.memory_feature_enabled";
pub const GENERATED: &str = "plugins.ml_commons.rag_pipeline_feature_enabled";

/// Whether the cluster has containers for the memory of agents (ADR 0353).
pub const AGENT_MEMORY: &str = "plugins.ml_commons.agentic_memory_enabled";

/// Whether memories in containers run out (ADR 0370), and the hours between two runs, with the seconds that a run rests after
/// each container that it removed something from.
pub const RETENTION: &str = "plugins.ml_commons.memory.retention_enabled";
pub const RETENTION_HOURS: &str = "plugins.ml_commons.memory.retention_job_interval_hours";
pub const RETENTION_REST: &str = "plugins.ml_commons.memory.retention_job_throttle_seconds";

/// After how many days words go whose conversation is gone, and those in containers without conversations.
pub const ORPHAN_DAYS: &str = "plugins.ml_commons.memory.orphan_ttl_days";
pub const WORDS_DAYS: &str = "plugins.ml_commons.memory.working_memory_ttl_days";

/// The limits for containers without rules of their own.
pub const SESSION_DAYS: &str = "plugins.ml_commons.memory.default_session_retention_days";
pub const MOST_SESSIONS: &str = "plugins.ml_commons.memory.default_session_max_count";
pub const MOST_FACTS: &str = "plugins.ml_commons.memory.default_long_term_max_count";
pub const MOST_HISTORY: &str = "plugins.ml_commons.memory.default_history_max_count";

/// Whether the cluster has agents (ADR 0351).
pub const AGENTS: &str = "plugins.ml_commons.agent_framework_enabled";

/// Whether models and agents may answer bit by bit (ADR 0375).
pub const STREAMS: &str = "plugins.ml_commons.stream_enabled";

/// Whether the cluster lends tools to other programs (ADR 0352).
pub const MCP: &str = "plugins.ml_commons.mcp_server_enabled";

/// Whether a request may say where a model is fetched from, and which addresses it may name.
pub const VIA_URL: &str = "plugins.ml_commons.allow_registering_model_via_url";
/// Whether a client may send a model itself, in chunks (ADR 0374).
pub const VIA_FILE: &str = "plugins.ml_commons.allow_registering_model_via_local_file";
pub const TRUSTED_URL: &str = "plugins.ml_commons.trusted_url_regex";
pub const DEFAULT_TRUSTED_URL: &str =
    r"^(https?|ftp|file)://[-a-zA-Z0-9+&@#/%?=~_|!:,.;]*[-a-zA-Z0-9+&@#/%=~_|]";

/// Settings that OpenSearch's guides change, and that mean nothing here: every node calls and runs models, and
/// `ml.model_memory_mb` limits their memory.
pub const ML_NODES: &str = "plugins.ml_commons.only_run_on_ml_node";
pub const MEMORY: &str = "plugins.ml_commons.native_memory_threshold";

/// Settings that would limit who gets at a connector or a model. They cannot be turned on.
pub const MODEL_ACCESS: &str = "plugins.ml_commons.model_access_control_enabled";
pub const CONNECTOR_ACCESS: &str = "plugins.ml_commons.connector_access_control_enabled";

/// What OpenSearch trusts from the start, as JSON.
pub const DEFAULT_TRUSTED: &str = r#"[
"^https://runtime\\.sagemaker\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com/.*$",
"^https://api\\.sagemaker\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com/.*$",
"^https://api\\.openai\\.com/.*$",
"^https://api\\.cohere\\.ai/.*$",
"^https://api\\.deepseek\\.com/.*$",
"^https://generativelanguage\\.googleapis\\.com/.*$",
"^https://([a-z0-9][a-z0-9-]*-)?aiplatform\\.googleapis\\.com/.*$",
"^https://bedrock-runtime\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com/.*$",
"^https://bedrock-agent-runtime\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com/.*$",
"^https://bedrock\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com/.*$",
"^https://textract\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com$",
"^https://comprehend\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com$",
"^https://rekognition(-fips)?\\.[a-z]{2,4}-[a-z]+(-[a-z]+)?-[0-9]+\\.amazonaws\\.com$"
]"#;

/// The refusal of a request for `what` while the setting `name` is off.
#[must_use]
pub fn disabled(what: &str, name: &str) -> Refusal {
    let reason = format!(
        "{what} is currently disabled. To enable it, update the setting \"{name}\" to true."
    );
    Refusal {
        kind: "illegal_state_exception",
        ..Refusal::status(500, reason)
    }
}

/// The most bytes that all expressions together take once they are read.
const MAX_BYTES: usize = 10 * 1024 * 1024;

/// The expressions in `value`: a list, or a text with commas between them.
pub(crate) fn listed(value: &Value) -> Vec<String> {
    match value {
        Value::Array(entries) => entries
            .iter()
            .map(|entry| {
                entry
                    .as_str()
                    .map_or_else(|| entry.to_string(), str::to_owned)
            })
            .collect(),
        Value::String(text) => text
            .split(',')
            .map(|entry| entry.trim().to_owned())
            .filter(|entry| !entry.is_empty())
            .collect(),
        other => vec![other.to_string()],
    }
}

/// The expressions of `entries`, each of which has to fit all of a URL.
fn compiled(entries: &[String]) -> Result<RegexSet, regex::Error> {
    let whole = entries.iter().map(|entry| format!("^(?:{entry})$"));
    regex::RegexSetBuilder::new(whole)
        .size_limit(MAX_BYTES)
        .build()
}

/// `value` of the setting `name` as it is kept: a list of regular expressions.
///
/// # Errors
///
/// One of them cannot be read.
pub fn check(name: &str, value: &Value) -> Result<Value, OpenSearchError> {
    let entries = listed(value);
    compiled(&entries).map_err(|err| {
        OpenSearchError::illegal_argument(format!(
            "Failed to parse value {value} for setting [{name}]: {err}"
        ))
    })?;
    Ok(Value::from(entries))
}

/// The expressions that are in force, kept while the setting stays as it is.
#[derive(Debug, Default)]
pub struct Trusted(Mutex<Option<(String, RegexSet)>>);

impl Trusted {
    /// Refuses `url` unless the cluster trusts it.
    ///
    /// # Errors
    ///
    /// No expression fits it.
    pub fn check(&self, settings: &Store, url: &str) -> Result<(), Refusal> {
        let written = settings
            .get(TRUSTED)
            .unwrap_or_else(|| DEFAULT_TRUSTED.to_owned());
        let mut kept = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if kept.as_ref().is_none_or(|(known, _)| *known != written) {
            let entries = serde_json::from_str(&written).map(|value| listed(&value));
            let set = compiled(&entries.unwrap_or_default());
            *kept = set.ok().map(|set| (written, set));
        }
        if kept.as_ref().is_some_and(|(_, set)| set.is_match(url)) {
            return Ok(());
        }
        Err(Refusal::bad(
            "Connector URL is not matching the trusted connector endpoint regex",
        ))
    }
}

#[cfg(test)]
mod tests;
