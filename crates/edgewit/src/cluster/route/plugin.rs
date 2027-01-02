//! Where requests to the APIs of OpenSearch's plugins run.

use axum::http::Method;

use super::Kind;

/// What a request to `/_plugins/` and `segments` is; `write` says whether its method changes something.
pub(super) fn classify_plugin(method: &Method, segments: &[&str], write: bool) -> Kind {
    match segments {
        ["_replication", "autofollow_stats" | "follower_stats"] if method == Method::GET => {
            Kind::Manager
        }
        // It trains one model at a time.
        ["_knn", "models", ..] if write && segments.last() != Some(&"_search") => Kind::Manager,
        // The manager runs the monitors and workflows, so runs and changes of the alerts keep out of each other's way there.
        ["_alerting", "stats"]
        | ["_alerting", "monitors" | "workflows", "_execute"]
        | ["_alerting", "monitors" | "workflows", _, "_execute"]
        | ["_alerting", "monitors" | "workflows", _, "_acknowledge", "alerts"]
        | ["_security_analytics", "detectors", _, "_acknowledge", "alerts"]
        // It keeps the tasks of the agents that nobody waits for.
        | ["_ml", "agents", _, "_execute"]
        // It keeps the models that learn from rows, and the tasks that train them.
        | ["_ml", "_train", _]
        // It carries the workflows out, each step as a request of its own.
        | ["_flow_framework", ..] => Kind::Manager,
        // Its job reads the databases, and a new datasource wakes it.
        ["geospatial", "ip2geo", ..] if write => Kind::Manager,
        ["_ml", rest @ ..] if method == Method::GET && asks_model_nodes(rest) => Kind::NodesStats,
        // The chunk of a model is a document, and the last one changes the model.
        ["_ml", "models", _, "chunk" | "upload_chunk", _] => Kind::RemoteMetadata,
        // A model is called from the node that is asked.
        ["_alerting", "monitors", "_search"]
        | ["_security_analytics", .., "_search"]
        | ["_ism", "explain", ..]
        | ["_ml", .., "_predict" | "_search"]
        | ["_ml", _, _, "_predict" | "_execute", "stream"]
        // Conversations and what agents remember are documents, which find their node themselves.
        | ["_ml", "_predict" | "_train_predict" | "_execute" | "memory" | "memory_containers" | "tools", ..]
        | ["_ml", "mcp"]
        | ["_knn", "models", _] => Kind::Local,
        ["_anomaly_detection" | "_forecast", rest @ ..] => detection(rest, write),
        // Where a new monitor or detector starts is written into an index first.
        ["_alerting", "monitors" | "workflows", ..]
        | ["_security_analytics", ..]
        | ["_search_relevance", "experiments", "schedule", ..]
        | ["_replication", _, "_start" | "_update"]
            if write =>
        {
            Kind::RemoteMetadata
        }
        ["_transform"] | ["_transform", "_preview"] if method == Method::POST => Kind::Search,
        [
            "_ism" | "_rollup" | "_sm" | "_replication" | "_transform" | "_ml",
            ..,
        ]
        | ["_notifications", "configs", ..]
        | ["_query", "settings" | "_datasources", ..]
            if write =>
        {
            Kind::Metadata
        }
        ["_sql"] | ["_sql", "close"] => Kind::Sql,
        ["_ppl"] => Kind::Search,
        ["_asynchronous_search", rest @ ..] => asynchronous(rest),
        ["_knn" | "_neural" | "_ltr", "stats", ..]
        | ["_knn" | "_neural" | "_ltr", _, "stats", ..]
        | ["_security", "api", "certificates", ..]
        | ["geospatial", "_upload", "stats"] => Kind::NodesStats,
        // Every data node reads the copies it has.
        ["_knn", "warmup" | "clear_cache", _] | ["_refresh_search_analyzers", _] => Kind::Broadcast,
        _ => Kind::Local,
    }
}

/// Whether each node has to answer for its models. What comes before `stats` is a node, unless it is something that has
/// documents, one of which can be called `stats`.
fn asks_model_nodes(rest: &[&str]) -> bool {
    match rest {
        [
            "connectors" | "controllers" | "models" | "model_groups" | "tasks" | "agents" | "tools"
            | "memory" | "memory_containers" | "mcp",
            ..,
        ] => false,
        ["stats" | "profile", ..] | [_, "stats", ..] => true,
        _ => false,
    }
}

/// What a request for `/_plugins/_anomaly_detection` or `/_plugins/_forecast` and the segments `rest` is.
fn detection(rest: &[&str], write: bool) -> Kind {
    match rest {
        // The manager has the models of the detectors.
        ["stats", ..] | [_, "stats", ..] | ["detectors" | "forecasters", _, "_profile", ..] => {
            Kind::Manager
        }
        [
            "detectors" | "forecasters",
            "_validate" | "_suggest" | "results",
            ..,
        ]
        | ["detectors", .., "_preview" | "_search" | "_topAnomalies"]
        | ["forecasters", .., "_search" | "_topForecasts"] => Kind::Local,
        // The documents of a new one are searched before it is written.
        _ if write => Kind::RemoteMetadata,
        _ => Kind::Local,
    }
}

/// What a request for `/_plugins/_asynchronous_search` and the segments `rest` is.
fn asynchronous(rest: &[&str]) -> Kind {
    match rest {
        [] => Kind::Search,
        ["stats"] | ["_nodes", _, "stats"] => Kind::NodesStats,
        [id] => Kind::AsyncSearch {
            id: (*id).to_owned(),
        },
        _ => Kind::Local,
    }
}
