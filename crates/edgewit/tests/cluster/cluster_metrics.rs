//! Monitors of the state of other clusters (ADR 0464). A cluster may name itself, so one is enough.

use edgewit_testkit_ports::free_port;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Cluster, secured};

const MONITORS: &str = "/_plugins/_alerting/monitors";
const INDEXES: &str = "/_plugins/_alerting/remote/indexes?indexes=";

/// Fires for each of `clusters` whose answer to `path` makes `condition` true.
fn watches(path: &str, clusters: &[&str], condition: &str) -> String {
    json!({
        "name": "clusters",
        "monitor_type": "cluster_metrics_monitor",
        "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"uri": {"path": path, "clusters": clusters}}],
        "triggers": [{"query_level_trigger": {
            "id": "T", "name": "bad", "severity": "1", "actions": [],
            "condition": {"script": {"source": condition, "lang": "painless"}},
        }}],
    })
    .to_string()
}

impl Cluster {
    /// Names this cluster `west` too, and one that is not there `gone`; answers the own name.
    async fn names_itself(&self, at: usize) -> String {
        let seed = format!("127.0.0.1:{}", self.nodes[0].transport);
        let nowhere = format!("127.0.0.1:{}", free_port());
        let settings = json!({"persistent": {
            "cluster.remote.west.seeds": [seed],
            "cluster.remote.gone.seeds": [nowhere],
        }});
        let settings = settings.to_string();
        let (status, answer) = self
            .call(at, Method::PUT, "/_cluster/settings", Some(&settings))
            .await;
        assert_eq!(status, StatusCode::OK, "{answer}");
        let is_there = |info: &Value| info["west"]["connected"] == json!(true);
        self.wait(at, "/_remote/info", is_there).await;
        let root = self.get(at, "/").await;
        root["cluster_name"].as_str().expect("a name").to_owned()
    }

    /// Makes the monitor and runs it: its answer, and its alerts.
    async fn runs(&self, at: usize, monitor: &str) -> (Value, Value) {
        let (status, made) = self.call(at, Method::POST, MONITORS, Some(monitor)).await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let id = made["_id"].as_str().expect("an id");
        let run = format!("{MONITORS}/{id}/_execute");
        let (status, ran) = self.call(at, Method::POST, &run, None).await;
        assert_eq!(status, StatusCode::OK, "{ran}");
        let alerts = format!("{MONITORS}/alerts?monitorId={id}");
        let mut alerts = self.get(at, &alerts).await;
        (ran, alerts["alerts"].take())
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn a_monitor_looks_at_each_cluster_that_it_names() {
    let cluster = Cluster::start().await;
    let at = cluster.follower().await;
    let own = cluster.names_itself(at).await;
    let (status, answer) = cluster
        .call(
            at,
            Method::PUT,
            "/logs/_doc/1?refresh=true",
            Some(r#"{"n":1}"#),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let red = "for (cluster in ctx.results[0].values()) { for (row in cluster.indices) { \
               if (row.index == 'logs') { return true } } } return false";
    let monitor = watches("_cat/indices", &["west", &own], red);
    let (ran, alerts) = cluster.runs(at, &monitor).await;
    let mut names = vec![own.clone(), "west".to_owned()];
    names.sort();
    let fired = &ran["trigger_results"]["T"];
    let each: Vec<Value> = names
        .iter()
        .map(|name| json!({name: {"triggered": true}}))
        .collect();
    assert_eq!(fired["cluster_results"], json!(each), "{ran}");
    assert_eq!(alerts[0]["clusters"], json!(names), "{alerts}");

    let only = watches(
        "_cluster/health",
        &["west", &own],
        "ctx.results[0].containsKey('west')",
    );
    let (ran, alerts) = cluster.runs(at, &only).await;
    let answers = &ran["input_results"]["results"][0];
    assert_eq!(answers["west"]["cluster_name"], json!(own), "{ran}");
    assert_eq!(answers[&own]["number_of_nodes"], json!(4));
    assert_eq!(alerts[0]["clusters"], json!(["west"]));

    for (name, why) in [
        ("east", "no such remote cluster: [east]"),
        ("gone", "unable to reach remote cluster [gone]"),
    ] {
        let monitor = watches("_cluster/health", &[name], "return true");
        let (ran, alerts) = cluster.runs(at, &monitor).await;
        assert_eq!(ran["input_results"]["error"], json!(why));
        assert_eq!(alerts[0]["state"], json!("ERROR"));
        assert_eq!(
            alerts[0]["error_message"],
            json!(format!("Failed fetching inputs:\n{why}"))
        );
    }

    let is_green = |health: &Value| health["status"] == json!("green");
    cluster.wait(at, "/_cluster/health", is_green).await;
    let list = format!("{INDEXES}lo*,w*:logs,gone:x&include_mappings=true");
    let found = cluster.get(at, &list).await;
    let of = |name: &str, is_own: bool| {
        json!({
            "cluster": name, "health": "GREEN", "hub_cluster": is_own, "latency": found[name]["latency"],
            "indexes": {"logs": {"name": "logs", "health": "GREEN", "mappings": {"properties": {"n": {"type": "long"}}}}},
        })
    };
    assert_eq!(
        found,
        json!({own.as_str(): of(&own, true), "west": of("west", false)})
    );
}

/// Another cluster answers with the permissions that it gives the user who wrote the monitor.
#[tokio::test(flavor = "multi_thread")]
async fn another_cluster_answers_what_the_user_may_see() {
    let mut cluster = Cluster::start_as(secured::secured, Some(secured::login("admin"))).await;
    let at = cluster.follower().await;
    cluster.names_itself(at).await;
    let monitor = watches("_cluster/settings", &["west"], "return true");
    let (ran, _) = cluster.runs(at, &monitor).await;
    assert_eq!(ran["trigger_results"]["T"]["triggered"], true, "{ran}");

    cluster.auth = Some(secured::login("kirk"));
    let (ran, _) = cluster.runs(at, &monitor).await;
    let why = ran["input_results"]["error"].as_str().unwrap_or_default();
    assert!(why.contains("cluster:monitor/state"), "{ran}");
    assert_eq!(ran["trigger_results"]["T"]["triggered"], false, "{ran}");
}
