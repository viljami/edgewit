//! Which nodes answer a request to a plugin.

use axum::http::Method;

use super::Kind;

/// What a request to `/_plugins/` and `segments` is; `write` says whether its method changes something.
pub(super) fn classify(method: &Method, segments: &[&str], write: bool) -> Kind {
    match segments {
        ["_replication", "autofollow_stats" | "follower_stats"] if method == Method::GET => {
            Kind::Manager
        }
        // The manager runs the monitors, so runs and changes of the alerts keep out of each other's way there.
        ["_alerting", "stats"]
        | ["_alerting", "monitors", "_execute"]
        | ["_alerting", "monitors" | "workflows", _, "_execute"]
        | [
            "_alerting",
            "monitors" | "workflows",
            _,
            "_acknowledge",
            "alerts",
        ] => Kind::Manager,
        // A model is called from the node that is asked.
        ["_alerting", "monitors", "_search"]
        | ["_ml", .., "_predict" | "_search"]
        | ["_ml", "_predict", ..] => Kind::Local,
        ["_anomaly_detection", rest @ ..] => detection(rest, write),
        ["_search_relevance", "experiments", "schedule", ..] | ["_replication", _, "_start"]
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
        | ["_alerting", "monitors" | "workflows", ..]
            if write =>
        {
            Kind::Metadata
        }
        ["_sql"] | ["_sql", "close"] => Kind::Sql,
        ["_ppl"] => Kind::Search,
        ["_asynchronous_search", rest @ ..] => asynchronous(rest),
        _ => Kind::Local,
    }
}

/// What a request for `/_plugins/_anomaly_detection` and the segments `rest` is.
fn detection(rest: &[&str], write: bool) -> Kind {
    match rest {
        // The manager has the models of the detectors.
        ["stats", ..] | ["detectors", _, "_profile", ..] => Kind::Manager,
        ["detectors", "_validate" | "results", ..]
        | ["detectors", .., "_preview" | "_search" | "_topAnomalies"] => Kind::Local,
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
