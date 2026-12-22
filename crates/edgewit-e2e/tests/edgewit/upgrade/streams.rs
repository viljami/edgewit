//! A data stream in an upgraded cluster (ADR 0130). A cluster refuses one while a node runs a release that would drop
//! it, which the unit tests prove: until its release, this build has the version of the release before it.

use reqwest::Method;
use serde_json::json;

use crate::cluster::nodes::{Api, NAMES};

const STREAM: &str = "audit-app";

/// Creates the template of the stream, and the stream with a first document through each node.
pub async fn create(api: &Api) {
    let template = json!({"index_patterns": ["audit-*"], "data_stream": {}, "template": {
        "settings": {"number_of_shards": 3, "number_of_replicas": 1}}});
    let path = "/_index_template/audit";
    api.ok(0, Method::PUT, path, Some(&template)).await;
    write(api, 0).await;
}

/// Checks that every node still has the stream, and that each takes another write to it.
pub async fn check(api: &Api) {
    holds(api, NAMES.len()).await;
    write(api, NAMES.len()).await;
    holds(api, 2 * NAMES.len()).await;
}

async fn write(api: &Api, from: usize) {
    for at in 0..NAMES.len() {
        let path = format!("/{STREAM}/_create/{}", from + at);
        let document = json!({"@timestamp": 1_700_000_000_000_u64});
        let written = api.ok(at, Method::PUT, &path, Some(&document)).await;
        assert_eq!(written["_index"], format!(".ds-{STREAM}-000001"));
    }
    let refresh = format!("/{STREAM}/_refresh");
    api.ok(0, Method::POST, &refresh, None).await;
}

async fn holds(api: &Api, documents: usize) {
    for at in 0..NAMES.len() {
        let shown = api.ok(at, Method::GET, "/_data_stream", None).await;
        assert_eq!(shown["data_streams"][0]["name"], STREAM, "{shown}");
        let path = format!("/{STREAM}/_count");
        let count = api.ok(at, Method::GET, &path, None).await;
        assert_eq!(count["count"], documents, "on node {at}");
    }
}
