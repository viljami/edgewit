//! Data that uses each feature Edgewit stores something for, written by the old release and checked on every node
//! after each step: indexes from a template, an alias, a rollup, a snapshot, users and roles.

use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde_json::{Value, json};

use crate::cluster::{
    load::Documents,
    nodes::{Api, NAMES},
    written::{self, assert_same, documents},
};

/// Obviously fake.
const ANALYST: (&str, &str) = ("analyst", "changeme-Battery-Staple-9");

/// An index no one writes to after the old release did.
const ARCHIVE: &str = "archive";

/// What the old release answered, to compare with.
pub struct Stored {
    archive: Documents,
    rolled_up: Value,
}

impl Stored {
    /// Creates everything on node 0, the written indexes included: `orders` takes its settings from the template.
    pub async fn create(api: &Api) -> Self {
        let put = |path: &'static str, body: Value| async move {
            api.ok(0, Method::PUT, path, Some(&body)).await
        };
        put(
            "/_index_template/orders",
            json!({"index_patterns": ["orders*"], "template": {
                "settings": {"number_of_shards": 3, "number_of_replicas": 1},
                "mappings": written::mappings(), "aliases": {"all-orders": {}}}}),
        )
        .await;
        put("/orders", json!({})).await;
        written::create(api, &["events", "journal"]).await;
        put(
            "/archive",
            json!({"settings": {"number_of_shards": 3, "number_of_replicas": 1}, "mappings": {"properties": {
                "t": {"type": "date"}, "s": {"type": "keyword"}, "v": {"type": "long"}, "text": {"type": "text"}}}}),
        )
        .await;
        let mut archive = Documents::new();
        for n in 0..250 {
            let document = json!({"t": 1_700_000_000_000_i64 + n * 60_000, "s": format!("s{}", n % 3), "v": n,
                "text": format!("reading {n} of the old release")});
            let path = format!("/{ARCHIVE}/_doc/{n}");
            api.ok(0, Method::PUT, &path, Some(&document)).await;
            archive.insert(n.to_string(), document);
        }
        api.ok(0, Method::POST, "/_refresh", None).await;
        put(
            "/_plugins/_rollup/jobs/hourly",
            json!({"rollup": {
                "source_index": ARCHIVE, "target_index": "archive-hourly", "description": "hourly",
                "schedule": {"interval": {"period": 1, "unit": "Seconds"}}, "page_size": 100, "continuous": false,
                "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}},
                    {"terms": {"source_field": "s"}}],
                "metrics": [{"source_field": "v", "metrics": [{"value_count": {}}, {"sum": {}}]}]}}),
        )
        .await;
        put(
            "/_snapshot/backups",
            json!({"type": "fs", "settings": {"location": "/backups"}}),
        )
        .await;
        put(
            "/_snapshot/backups/before?wait_for_completion=true",
            json!({"indices": ARCHIVE}),
        )
        .await;
        put(
            "/_plugins/_security/api/roles/ops_reader",
            json!({"cluster_permissions": ["cluster_composite_ops_ro"], "index_permissions": [{
                "index_patterns": ["orders*"], "dls": r#"{"term": {"team": "ops"}}"#, "allowed_actions": ["read"]}]}),
        )
        .await;
        put(
            "/_plugins/_security/api/internalusers/analyst",
            json!({"password": ANALYST.1, "opendistro_security_roles": ["ops_reader"]}),
        )
        .await;
        Self {
            archive,
            rolled_up: finished_rollup(api).await,
        }
    }

    /// Checks everything on every node: each node reads it through itself, whatever release the others run.
    pub async fn check(&self, api: &Api, step: usize) {
        for at in 0..NAMES.len() {
            for copy in ["_primary", "_replica"] {
                let held = documents(api, at, ARCHIVE, copy).await;
                assert_same(&held, &self.archive, "the archive");
            }
            let text = json!({"query": {"match": {"text": "17"}}});
            let found = api
                .ok(at, Method::POST, "/archive/_search", Some(&text))
                .await;
            assert_eq!(found["hits"]["hits"][0]["_id"], "17", "{found}");
            let template = api
                .ok(at, Method::GET, "/_index_template/orders", None)
                .await;
            assert_eq!(template["index_templates"][0]["name"], "orders");
            let alias = api.ok(at, Method::GET, "/_alias/all-orders", None).await;
            assert!(alias.get("orders").is_some(), "{alias}");
            restricted(api, at).await;
        }
        assert_eq!(rolled_up(api).await, self.rolled_up);
        self.restore(api, step).await;
    }

    /// Restores the old release's snapshot under a new name, on the node replaced last.
    async fn restore(&self, api: &Api, step: usize) {
        let at = step % NAMES.len();
        let name = format!("restored-{step}");
        let body =
            json!({"indices": ARCHIVE, "rename_pattern": ARCHIVE, "rename_replacement": name});
        let path = "/_snapshot/backups/before/_restore?wait_for_completion=true";
        let restored = api.ok(at, Method::POST, path, Some(&body)).await;
        assert_eq!(restored["snapshot"]["shards"]["failed"], 0, "{restored}");
        let held = documents(api, at, &name, "_primary").await;
        assert_same(&held, &self.archive, "the restored snapshot");
        api.ok(at, Method::DELETE, &format!("/{name}"), None).await;
    }
}

/// The analyst signs in on node `at`, sees only what the role shows, and nothing of the other indexes.
async fn restricted(api: &Api, at: usize) {
    let body = json!({"size": 0, "aggs": {"teams": {"terms": {"field": "team"}}}});
    let search = |index: &'static str| {
        let (path, body) = (format!("/{index}/_search"), body.clone());
        async move {
            api.send_as(ANALYST, at, Method::POST, &path, Some(&body))
                .await
                .expect("an answer")
        }
    };
    let (status, seen) = search("orders").await;
    assert_eq!(status, StatusCode::OK, "{seen}");
    let teams = seen["aggregations"]["teams"]["buckets"]
        .as_array()
        .expect("buckets");
    let teams: Vec<&Value> = teams.iter().map(|bucket| &bucket["key"]).collect();
    assert_eq!(teams, ["ops"]);
    assert_eq!(search(ARCHIVE).await.0, StatusCode::FORBIDDEN);
}

/// What the rollup holds, by sensor, from a node that holds its shard: before release 25 the others
/// refuse to search it (ADR 0022).
async fn rolled_up(api: &Api) -> Value {
    let body = json!({"size": 0, "aggs": {"sensors": {"terms": {"field": "s"},
        "aggs": {"n": {"value_count": {"field": "v"}}, "sum": {"sum": {"field": "v"}}}}}});
    let mut refused = Vec::new();
    for at in 0..NAMES.len() {
        let path = "/archive-hourly/_search";
        let (status, answer) = api
            .send(at, Method::POST, path, Some(&body))
            .await
            .expect("an answer");
        if status == StatusCode::OK {
            return answer["aggregations"]["sensors"]["buckets"].clone();
        }
        assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
        refused.push(answer);
    }
    panic!("no node searches the rollup: {refused:?}");
}

/// [`rolled_up`] once the job has ended.
async fn finished_rollup(api: &Api) -> Value {
    let started = Instant::now();
    loop {
        let path = "/_plugins/_rollup/jobs/hourly/_explain";
        let explained = api.ok(0, Method::GET, path, None).await;
        if explained["hourly"]["rollup_metadata"]["status"] == "finished" {
            break;
        }
        assert!(
            started.elapsed() < Duration::from_mins(1),
            "the rollup never finished: {explained}"
        );
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
    api.ok(0, Method::POST, "/archive-hourly/_refresh", None)
        .await;
    let rolled_up = rolled_up(api).await;
    assert_eq!(
        rolled_up.as_array().map(Vec::len),
        Some(3),
        "one bucket for each sensor: {rolled_up}"
    );
    rolled_up
}
