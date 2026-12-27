//! The steps that a node can be.

use serde_json::{Map, Value, json};

use crate::Refusal;

/// The name of the plugin that most steps are for.
const ML: &str = "opensearch-ml";

/// A kind of step.
#[derive(Debug, PartialEq, Eq)]
pub struct Step {
    pub name: &'static str,
    /// What it cannot do without.
    pub inputs: &'static [&'static str],
    /// What else it takes.
    pub also: &'static [&'static str],
    pub outputs: &'static [&'static str],
    /// Whether it asks the API of ML Commons.
    is_ml: bool,
    /// How it is shown, and how many seconds it may take.
    timeout: Option<(&'static str, u64)>,
    /// What the id of the thing that it makes is called.
    pub makes: Option<&'static str>,
    /// The step that changes the thing.
    pub update: Option<&'static str>,
}

/// How long a step may take that says nothing about it.
const SECONDS: u64 = 10;

const STEP: Step = Step {
    name: "",
    inputs: &[],
    also: &[],
    outputs: &[],
    is_ml: false,
    timeout: None,
    makes: None,
    update: None,
};

const MODEL: Step = Step {
    is_ml: true,
    outputs: &["model_id", "register_model_status"],
    makes: Some("model_id"),
    ..STEP
};

const LOCAL: Step = Step {
    timeout: Some(("1m", 60)),
    ..MODEL
};

const PIPELINE: Step = Step {
    inputs: &["pipeline_id", "configurations"],
    outputs: &["pipeline_id"],
    makes: Some("pipeline_id"),
    ..STEP
};

/// Changes something that another step made.
const UPDATE_PIPELINE: Step = Step {
    makes: None,
    ..PIPELINE
};

const STEPS: [Step; 21] = [
    Step {
        name: "noop",
        also: &["delay"],
        ..STEP
    },
    Step {
        name: "create_index",
        inputs: &["index_name", "configurations"],
        outputs: &["index_name"],
        makes: Some("index_name"),
        update: Some("update_index"),
        ..STEP
    },
    Step {
        name: "update_index",
        inputs: &["index_name", "configurations"],
        outputs: &["index_name"],
        ..STEP
    },
    Step {
        name: "reindex",
        inputs: &["source_index", "destination_index"],
        also: &[
            "refresh",
            "requests_per_second",
            "require_alias",
            "slices",
            "max_docs",
        ],
        outputs: &["reindex"],
        ..STEP
    },
    Step {
        name: "create_connector",
        inputs: &[
            "name",
            "description",
            "version",
            "protocol",
            "parameters",
            "credential",
            "actions",
        ],
        also: &[
            "backend_roles",
            "add_all_backend_roles",
            "access_mode",
            "client_config",
            "url",
            "headers",
        ],
        outputs: &["connector_id"],
        is_ml: true,
        timeout: Some(("1m", 60)),
        makes: Some("connector_id"),
        ..STEP
    },
    Step {
        name: "register_local_custom_model",
        inputs: &[
            "name",
            "version",
            "model_format",
            "function_name",
            "model_content_hash_value",
            "url",
            "model_type",
            "embedding_dimension",
            "framework_type",
        ],
        also: &[
            "description",
            "model_group_id",
            "model_config",
            "all_config",
            "deploy",
            "interface",
            "is_enabled",
            "rate_limiter",
        ],
        ..LOCAL
    },
    Step {
        name: "register_local_sparse_encoding_model",
        inputs: &["name", "version", "model_format"],
        also: &[
            "description",
            "model_group_id",
            "function_name",
            "model_content_hash_value",
            "url",
            "deploy",
            "is_enabled",
            "rate_limiter",
        ],
        outputs: &[
            "model_id",
            "register_model_status",
            "function_name",
            "model_content_hash_value",
            "url",
        ],
        ..LOCAL
    },
    Step {
        name: "register_local_pretrained_model",
        inputs: &["name", "version", "model_format"],
        also: &[
            "description",
            "model_group_id",
            "deploy",
            "is_enabled",
            "rate_limiter",
        ],
        ..LOCAL
    },
    Step {
        name: "register_remote_model",
        inputs: &["name", "connector_id"],
        also: &[
            "model_group_id",
            "description",
            "deploy",
            "guardrails",
            "interface",
            "is_enabled",
            "rate_limiter",
            "backend_roles",
            "add_all_backend_roles",
            "access_mode",
        ],
        ..MODEL
    },
    Step {
        name: "register_model_group",
        inputs: &["name"],
        also: &[
            "description",
            "backend_roles",
            "access_mode",
            "add_all_backend_roles",
        ],
        outputs: &["model_group_id", "model_group_status"],
        makes: Some("model_group_id"),
        ..MODEL
    },
    Step {
        name: "deploy_model",
        inputs: &["model_id"],
        outputs: &["model_id"],
        timeout: Some(("15s", 15)),
        ..MODEL
    },
    Step {
        name: "undeploy_model",
        inputs: &["model_id"],
        outputs: &["success"],
        makes: None,
        ..MODEL
    },
    Step {
        name: "delete_model",
        inputs: &["model_id"],
        outputs: &["model_id"],
        makes: None,
        ..MODEL
    },
    Step {
        name: "delete_connector",
        inputs: &["connector_id"],
        outputs: &["connector_id"],
        makes: None,
        ..MODEL
    },
    Step {
        name: "register_agent",
        inputs: &["name", "type"],
        also: &[
            "description",
            "llm",
            "model",
            "tools",
            "tools_order",
            "parameters",
            "memory",
            "app_type",
            "context_management_name",
            "context_management",
        ],
        outputs: &["agent_id"],
        makes: Some("agent_id"),
        ..MODEL
    },
    Step {
        name: "delete_agent",
        inputs: &["agent_id"],
        outputs: &["agent_id"],
        makes: None,
        ..MODEL
    },
    Step {
        name: "create_tool",
        inputs: &["type"],
        also: &[
            "name",
            "description",
            "parameters",
            "attributes",
            "config",
            "include_output_in_agent_response",
        ],
        outputs: &["tools"],
        makes: None,
        ..MODEL
    },
    Step {
        name: "create_ingest_pipeline",
        update: Some("update_ingest_pipeline"),
        ..PIPELINE
    },
    Step {
        name: "update_ingest_pipeline",
        ..UPDATE_PIPELINE
    },
    Step {
        name: "create_search_pipeline",
        update: Some("update_search_pipeline"),
        ..PIPELINE
    },
    Step {
        name: "update_search_pipeline",
        ..UPDATE_PIPELINE
    },
];

/// The steps that only taking a workflow apart does, so that no template deletes what it did not make.
pub const DENIED: [&str; 3] = [
    "delete_index",
    "delete_ingest_pipeline",
    "delete_search_pipeline",
];

/// The step `name`.
///
/// # Errors
///
/// 501 without it.
pub fn find(name: &str) -> Result<&'static Step, Refusal> {
    let mut steps = STEPS.iter();
    steps.find(|step| step.name == name).ok_or_else(|| {
        Refusal::new(
            501,
            format!("Workflow step type [{name}] is not implemented."),
        )
    })
}

impl Step {
    /// How many seconds the step may take.
    #[must_use]
    pub const fn seconds(&self) -> u64 {
        match self.timeout {
            Some((_, seconds)) => seconds,
            None => SECONDS,
        }
    }

    fn show(&self) -> Value {
        let plugins: &[&str] = if self.is_ml { &[ML] } else { &[] };
        let mut shown = json!({
            "inputs": self.inputs,
            "outputs": self.outputs,
            "required_plugins": plugins,
        });
        if let Some((timeout, _)) = self.timeout {
            shown["timeout"] = timeout.into();
        }
        shown
    }
}

/// The steps in `names`, or all of them, as `_steps` shows them.
///
/// # Errors
///
/// There is none with one of the names.
pub fn show(names: Option<&str>) -> Result<Value, Refusal> {
    let find = |name: &str| STEPS.iter().find(|step| step.name == name);
    let steps: Option<Vec<&Step>> = match names {
        None => Some(STEPS.iter().collect()),
        Some(names) => names.split(',').map(find).collect(),
    };
    let steps = steps.ok_or_else(|| Refusal::bad("Failed to retrieve workflow step json."))?;
    let shown: Map<String, Value> = steps
        .into_iter()
        .map(|step| (step.name.to_owned(), step.show()))
        .collect();
    Ok(shown.into())
}

#[cfg(test)]
mod tests;
