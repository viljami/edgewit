//! The actions of ML Commons: models, connectors, agents and their memory.

use super::{Access, UNCLASSIFIED, cluster};

/// The actions of the containers with the memory of agents (ADR 0353), after `memory_containers`.
fn containers(method: &str, rest: &[&str]) -> &'static str {
    match (method, rest) {
        ("POST", ["_create"]) => "cluster:admin/opensearch/ml/memory_containers/create",
        (_, ["_search"]) => "cluster:admin/opensearch/ml/memory_containers/search",
        ("POST", ["_retention", "_execute"]) => {
            "cluster:admin/opensearch/ml/memory_containers/retention/execute"
        }
        ("POST", ["_retention", "_dry_run"] | [_, "_retention", "_dry_run"]) => {
            "cluster:admin/opensearch/ml/memory_containers/retention_dry_run"
        }
        ("GET" | "HEAD", [_]) => "cluster:admin/opensearch/ml/memory_containers/get",
        ("PUT", [_]) => "cluster:admin/opensearch/ml/memory_containers/update",
        ("DELETE", [_]) => "cluster:admin/opensearch/ml/memory_containers/delete",
        ("POST", [_, "memories"]) => "cluster:admin/opensearch/ml/memory_containers/memories/add",
        ("POST", [_, "memories", "sessions"]) => {
            "cluster:admin/opensearch/ml/memory_containers/sessions/create"
        }
        (_, [_, "memories", _, "_search"]) => {
            "cluster:admin/opensearch/ml/memory_containers/memories/search"
        }
        (_, [_, "memories", _, "_semantic_search"]) => {
            "cluster:admin/opensearch/ml/memory_containers/memories/semantic_search"
        }
        (_, [_, "memories", _, "_hybrid_search"]) => {
            "cluster:admin/opensearch/ml/memory_containers/memories/hybrid_search"
        }
        (_, [_, "memories", _, "_delete_by_query"]) => {
            "cluster:admin/opensearch/ml/memory_containers/memories/delete_by_query"
        }
        ("GET" | "HEAD", [_, "memories", _, _]) => {
            "cluster:admin/opensearch/ml/memory_containers/memory/get"
        }
        ("PUT", [_, "memories", _, _]) => {
            "cluster:admin/opensearch/ml/memory_containers/memory/update"
        }
        ("DELETE", [_, "memories", _, _]) => {
            "cluster:admin/opensearch/ml/memory_containers/memory/delete"
        }
        _ => UNCLASSIFIED,
    }
}

/// The actions of the ML Commons plugin (ADR 0340).
pub(super) fn action(method: &str, rest: &[&str]) -> Access {
    cluster(&[match (method, rest) {
        (_, ["connectors", "_create"]) => "cluster:admin/opensearch/ml/create_connector",
        (_, ["connectors", "_search"]) => "cluster:admin/opensearch/ml/connectors/search",
        ("GET" | "HEAD", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/get",
        ("PUT", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/update",
        ("DELETE", ["connectors", _]) => "cluster:admin/opensearch/ml/connectors/delete",
        (_, ["models", "_register" | "_upload"]) => "cluster:admin/opensearch/ml/register_model",
        (_, ["models", "_search"]) => "cluster:admin/opensearch/ml/models/search",
        (_, ["models", _, "_deploy" | "_load"]) => "cluster:admin/opensearch/ml/deploy_model",
        (_, ["models", "_undeploy" | "_unload"] | ["models", _, "_undeploy" | "_unload"]) => {
            "cluster:admin/opensearch/ml/undeploy_models"
        }
        (_, ["models", _, "_predict", "stream"]) => "cluster:admin/opensearch/ml/predict/stream",
        (_, ["agents", _, "_execute", "stream"]) => "cluster:admin/opensearch/ml/execute/stream",
        (_, ["models", _, "_predict"] | ["_predict", _, _]) => {
            "cluster:admin/opensearch/ml/predict"
        }
        (_, ["_train", _]) => "cluster:admin/opensearch/ml/train",
        (_, ["_train_predict", _]) => "cluster:admin/opensearch/ml/trainAndPredict",
        (_, ["models", "_register_meta" | "meta"]) => {
            "cluster:admin/opensearch/ml/register_model_meta"
        }
        (_, ["models", _, "upload_chunk" | "chunk", _]) => {
            "cluster:admin/opensearch/ml/upload_model_chunk"
        }
        ("GET" | "HEAD", ["controllers", _]) => "cluster:admin/opensearch/ml/controllers/get",
        ("POST", ["controllers", _]) => "cluster:admin/opensearch/ml/controllers/create",
        ("PUT", ["controllers", _]) => "cluster:admin/opensearch/ml/controllers/update",
        ("DELETE", ["controllers", _]) => "cluster:admin/opensearch/ml/controllers/delete",
        ("GET" | "HEAD", ["models", _]) => "cluster:admin/opensearch/ml/models/get",
        ("PUT", ["models", _]) => "cluster:admin/opensearch/ml/models/update",
        ("DELETE", ["models", _]) => "cluster:admin/opensearch/ml/models/delete",
        (_, ["model_groups", "_register"]) => "cluster:admin/opensearch/ml/register_model_group",
        (_, ["model_groups", "_search"]) => "cluster:admin/opensearch/ml/model_groups/search",
        ("GET" | "HEAD", ["model_groups", _]) => "cluster:admin/opensearch/ml/model_groups/get",
        ("PUT", ["model_groups", _]) => "cluster:admin/opensearch/ml/update_model_group",
        ("DELETE", ["model_groups", _]) => "cluster:admin/opensearch/ml/model_groups/delete",
        (_, ["tasks", "_search"]) => "cluster:admin/opensearch/ml/tasks/search",
        ("GET" | "HEAD", ["tasks", _]) => "cluster:admin/opensearch/ml/tasks/get",
        ("DELETE", ["tasks", _]) => "cluster:admin/opensearch/ml/tasks/delete",
        (method, ["memory", rest @ ..]) => memory(method, rest),
        (_, ["agents", "_register"]) => "cluster:admin/opensearch/ml/agents/register",
        (_, ["agents", "_search"]) => "cluster:admin/opensearch/ml/agents/search",
        ("GET" | "HEAD", ["agents", _]) => "cluster:admin/opensearch/ml/agents/get",
        ("PUT", ["agents", _]) => "cluster:admin/opensearch/ml/agents/update",
        ("DELETE", ["agents", _]) => "cluster:admin/opensearch/ml/agents/delete",
        (_, ["agents", _, "_execute"] | ["tools", "_execute", _] | ["_execute", _]) => {
            "cluster:admin/opensearch/ml/execute"
        }
        (_, ["memory_containers", rest @ ..]) => containers(method, rest),
        (_, ["mcp"]) => "cluster:admin/opensearch/ml/mcp/server",
        (_, ["mcp", "tools", "_register"]) => "cluster:admin/opensearch/ml/mcp_tools/register",
        (_, ["mcp", "tools", "_update"]) => "cluster:admin/opensearch/ml/mcp_tools/update",
        (_, ["mcp", "tools", "_remove"]) => "cluster:admin/opensearch/ml/mcp_tools/remove",
        (_, ["mcp", "tools", ..]) => "cluster:admin/opensearch/ml/mcp_tools/list",
        (_, ["tools"]) => "cluster:admin/opensearch/ml/tools/list",
        (_, ["tools", _]) => "cluster:admin/opensearch/ml/tools/get",
        ("GET" | "HEAD", ["profile", ..]) => "cluster:admin/opensearch/ml/profile/nodes",
        ("GET" | "HEAD", ["stats", ..] | [_, "stats"] | [_, "stats", _]) => {
            "cluster:admin/opensearch/ml/stats/nodes"
        }
        _ => UNCLASSIFIED,
    }])
}

/// Conversations and their messages (ADR 0350), whose old names are in the actions.
fn memory(method: &str, rest: &[&str]) -> &'static str {
    match (method, rest) {
        ("POST", []) => "cluster:admin/opensearch/ml/memory/conversation/create",
        (_, []) => "cluster:admin/opensearch/ml/memory/conversation/list",
        (_, ["_search"]) => "cluster:admin/opensearch/ml/memory/conversation/search",
        (_, ["message", _, "traces"]) => "cluster:admin/opensearch/ml/memory/trace/get",
        ("PUT", ["message", _]) => "cluster:admin/opensearch/ml/memory/interaction/update",
        (_, ["message", _]) => "cluster:admin/opensearch/ml/memory/interaction/get",
        ("POST", [_, "messages"]) => "cluster:admin/opensearch/ml/memory/interaction/create",
        (_, [_, "messages"]) => "cluster:admin/opensearch/ml/memory/interaction/list",
        (_, [_, "_search"]) => "cluster:admin/opensearch/ml/memory/conversation/interaction/search",
        ("PUT", [_]) => "cluster:admin/opensearch/ml/memory/conversation/update",
        ("DELETE", [_]) => "cluster:admin/opensearch/ml/memory/conversation/delete",
        (_, [_]) => "cluster:admin/opensearch/ml/memory/conversation/get",
        _ => UNCLASSIFIED,
    }
}
