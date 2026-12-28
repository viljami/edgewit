//! The actions of the workflows that set things up. What their steps do is asked for by requests of their own.

use super::{Access, UNCLASSIFIED, cluster};

/// The action of `method` on `/_plugins/_flow_framework/` and `rest`.
pub(super) fn action(method: &str, rest: &[&str]) -> Access {
    let ["workflow", rest @ ..] = rest else {
        return cluster(&[UNCLASSIFIED]);
    };
    cluster(&[match (method, rest) {
        ("GET" | "HEAD" | "POST", ["_search"]) => {
            "cluster:admin/opensearch/flow_framework/workflow/search"
        }
        ("GET" | "HEAD" | "POST", ["state", "_search"]) => {
            "cluster:admin/opensearch/flow_framework/workflow_state/search"
        }
        ("GET" | "HEAD", ["_steps"]) => "cluster:admin/opensearch/flow_framework/workflow_step/get",
        ("GET" | "HEAD", [_, "_status"]) => {
            "cluster:admin/opensearch/flow_framework/workflow_state/get"
        }
        ("GET" | "HEAD", [_]) => "cluster:admin/opensearch/flow_framework/workflow/get",
        // OpenSearch has one action for a new template and a changed one.
        ("POST", []) | ("PUT", [_]) => "cluster:admin/opensearch/flow_framework/workflow/create",
        ("DELETE", [_]) => "cluster:admin/opensearch/flow_framework/workflow/delete",
        ("POST", [_, "_provision"]) => "cluster:admin/opensearch/flow_framework/workflow/provision",
        ("POST", [_, "_deprovision"]) => {
            "cluster:admin/opensearch/flow_framework/workflow/deprovision"
        }
        _ => UNCLASSIFIED,
    }])
}
