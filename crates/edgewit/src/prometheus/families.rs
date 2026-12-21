//! The gauges of the Prometheus exporter plugin for OpenSearch that Edgewit has figures for, named and labelled as
//! the plugin names and labels them, read from the answers of `_cluster/health?level=indices`, `_nodes/stats` and
//! `_stats`.
//! <https://github.com/Aiven-Open/prometheus-exporter-plugin-for-opensearch>

use serde_json::Value;

use super::{
    exposition::Exposition,
    gauges::{
        CLUSTER, CLUSTER_SHARDS, FS_PATH, Gauge, INDEX_SHARDS, INDEX_STATS, NODE_STATS, ROLES,
    },
};

/// What one scrape reads.
pub struct Scrape<'a> {
    pub cluster: &'a str,
    pub cluster_uuid: &'a str,
    pub node_id: &'a str,
    /// `GET /_cluster/health?level=indices`.
    pub health: &'a Value,
    /// This node's entry of `GET /_nodes/stats`.
    pub node: &'a Value,
    /// `GET /_stats`.
    pub indices: &'a Value,
    /// The `GET /` version labels of `version_info`, in the plugin's order.
    pub version: &'a [(&'a str, &'a str)],
}

/// Every gauge of `scrape`, in the plugin's order, each name after `prefix`.
#[must_use]
pub fn render(prefix: &str, scrape: &Scrape<'_>) -> String {
    let mut out = Exposition::new(prefix);
    let cluster = [
        ("cluster", scrape.cluster),
        ("cluster_uuid", scrape.cluster_uuid),
    ];
    cluster_gauges(&mut out, &cluster, scrape.health);
    let node_name = scrape.node["name"].as_str().unwrap_or_default();
    let node = [
        cluster[0],
        cluster[1],
        ("node", node_name),
        ("nodeid", scrape.node_id),
    ];
    node_gauges(&mut out, &node, scrape.node);
    index_gauges(&mut out, &cluster, scrape.health, scrape.indices);
    let version: Vec<(&str, &str)> = node.iter().chain(scrape.version).copied().collect();
    out.gauge(
        "version_info",
        "Constant 1, labelled with the version and build of the node that served the scrape (as returned by GET /)",
        &version,
        1.0,
    );
    out.render()
}

fn cluster_gauges(out: &mut Exposition, labels: &[(&str, &str)], health: &Value) {
    out.gauge(
        "cluster_status",
        "Cluster status",
        labels,
        status(&health["status"]),
    );
    read(out, "", CLUSTER, labels, health);
    for (kind, field) in CLUSTER_SHARDS {
        let with: Vec<_> = labels.iter().copied().chain([("type", *kind)]).collect();
        out.gauge(
            "cluster_shards_number",
            "Number of shards",
            &with,
            number(&health[field]),
        );
    }
}

fn node_gauges(out: &mut Exposition, labels: &[(&str, &str)], node: &Value) {
    let roles: Vec<&str> = node["roles"]
        .as_array()
        .map(|roles| roles.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let mut named: Vec<&str> = ROLES.iter().copied().chain(roles.iter().copied()).collect();
    named.sort_unstable();
    named.dedup();
    for role in named {
        let with: Vec<_> = labels.iter().copied().chain([("role", role)]).collect();
        out.gauge(
            "node_role_bool",
            "Node role",
            &with,
            f64::from(u8::from(roles.contains(&role))),
        );
    }
    read(out, "indices_", INDEX_STATS, labels, &node["indices"]);
    read(out, "", NODE_STATS, labels, node);
    for data in node["fs"]["data"].as_array().into_iter().flatten() {
        let text = |name: &str| data[name].as_str().unwrap_or_default().to_owned();
        let (path, mount, kind) = (text("path"), text("mount"), text("type"));
        let with: Vec<_> = labels
            .iter()
            .copied()
            .chain([
                ("path", path.as_str()),
                ("mount", mount.as_str()),
                ("type", kind.as_str()),
            ])
            .collect();
        read(out, "", FS_PATH, &with, data);
    }
}

fn index_gauges(out: &mut Exposition, labels: &[(&str, &str)], health: &Value, stats: &Value) {
    for (index, entry) in health["indices"].as_object().into_iter().flatten() {
        let with: Vec<_> = labels
            .iter()
            .copied()
            .chain([("index", index.as_str())])
            .collect();
        out.gauge(
            "index_status",
            "Index status",
            &with,
            status(&entry["status"]),
        );
        out.gauge(
            "index_replicas_number",
            "Number of replicas",
            &with,
            number(&entry["number_of_replicas"]),
        );
        for (kind, field) in INDEX_SHARDS {
            let with: Vec<_> = labels
                .iter()
                .copied()
                .chain([("type", *kind), ("index", index.as_str())])
                .collect();
            out.gauge(
                "index_shards_number",
                "Number of shards",
                &with,
                number(&entry[field]),
            );
        }
    }
    for (index, entry) in stats["indices"].as_object().into_iter().flatten() {
        for context in ["primaries", "total"] {
            let with: Vec<_> = labels
                .iter()
                .copied()
                .chain([("index", index.as_str()), ("context", context)])
                .collect();
            read(out, "index_", INDEX_STATS, &with, &entry[context]);
        }
    }
}

/// The gauges of `table` that `section` has a value for, each name after `prefix`.
fn read(
    out: &mut Exposition,
    prefix: &str,
    table: &[Gauge],
    labels: &[(&str, &str)],
    section: &Value,
) {
    for gauge in table {
        let value = gauge
            .path
            .split('.')
            .try_fold(section, |at, key| at.get(key));
        if let Some(value) = value.filter(|value| !value.is_null()) {
            let name = format!("{prefix}{}", gauge.name);
            out.gauge(&name, gauge.help, labels, number(value) * gauge.scale);
        }
    }
}

/// A health status as the plugin counts it: green 0, yellow 1, red 2.
fn status(value: &Value) -> f64 {
    match value.as_str() {
        Some("green") => 0.0,
        Some("yellow") => 1.0,
        _ => 2.0,
    }
}

/// A JSON number or boolean as a gauge value.
fn number(value: &Value) -> f64 {
    match value {
        Value::Bool(flag) => f64::from(u8::from(*flag)),
        _ => value.as_f64().unwrap_or(0.0),
    }
}
