//! The `nodes` part of `_cluster/stats`: the nodes asked, summed.

use std::collections::BTreeMap;

use serde_json::{Map, Value, json};

use super::metrics::Wanted;
use crate::{
    cluster::report::{Report, Reports},
    nodes_stats::system::percent,
};

/// The roles counted, beside OpenSearch's two names for one of them.
const ROLES: [&str; 5] = ["data", "ingest", "remote_cluster_client", "search", "warm"];

/// The part's `wanted` sections. `discovery` is this node's `discovery.type`, `pipelines` how many ingest pipelines
/// the cluster has.
pub(super) fn section(
    reports: &Reports,
    wanted: &Wanted,
    discovery: &str,
    pipelines: usize,
) -> Value {
    let answered: Vec<&Report> = reports.iter().filter_map(|(_, r)| r.as_ref()).collect();
    let mut versions: Vec<&str> = answered.iter().map(|r| r.version.as_str()).collect();
    versions.sort_unstable();
    versions.dedup();
    let mut out = Map::new();
    out.insert("count".to_owned(), counts(reports));
    out.insert("versions".to_owned(), json!(versions));
    let sections: [(&str, &dyn Fn() -> Value); 7] = [
        ("os", &|| os(&answered)),
        ("process", &|| process(&answered)),
        ("fs", &|| fs(&answered)),
        ("plugins", &|| json!([])),
        ("discovery_types", &|| json!({(discovery): answered.len()})),
        (
            "packaging_types",
            &|| json!([{"type": "edgewit", "count": answered.len()}]),
        ),
        (
            "ingest",
            &|| json!({"number_of_pipelines": pipelines, "processor_stats": {}}),
        ),
    ];
    for (name, section) in sections {
        if wanted.metric(name) {
            out.insert(name.to_owned(), section());
        }
    }
    Value::Object(out)
}

/// How many nodes there are, by role.
fn counts(reports: &Reports) -> Value {
    let answered = || {
        let answered = reports.iter().filter(|(_, report)| report.is_some());
        answered.map(|(member, _)| &member.roles)
    };
    let having = |role: &str| {
        answered()
            .filter(|roles| roles.iter().any(|name| name == role))
            .count()
    };
    let managers = having("cluster_manager");
    let mut out = json!({
        "total": answered().count(),
        "cluster_manager": managers,
        "coordinating_only": answered().filter(|roles| roles.is_empty()).count(),
        "master": managers,
    });
    for role in ROLES {
        out[role] = having(role).into();
    }
    out
}

/// `pointer` of the nodes' stats, where they have it.
fn figures<'a>(reports: &'a [&Report], pointer: &'a str) -> impl Iterator<Item = u64> + 'a {
    reports
        .iter()
        .filter_map(move |report| report.stats.pointer(pointer)?.as_u64())
}

fn os(reports: &[&Report]) -> Value {
    let processors: u64 = reports.iter().map(|report| report.processors).sum();
    let mut systems: BTreeMap<&str, u64> = BTreeMap::new();
    for system in reports.iter().filter_map(|r| r.system.as_deref()) {
        *systems.entry(system).or_default() += 1;
    }
    let systems = systems
        .iter()
        .map(|(name, count)| json!({"pretty_name": name, "count": count}));
    let sum = |name: &str| figures(reports, &format!("/os/mem/{name}")).sum::<u64>();
    let (total, free) = (sum("total_in_bytes"), sum("free_in_bytes"));
    let used = total.saturating_sub(free);
    json!({
        "available_processors": processors,
        "allocated_processors": processors,
        "names": [{"name": "Linux", "count": reports.len()}],
        "pretty_names": systems.collect::<Vec<_>>(),
        "mem": {
            "total_in_bytes": total,
            "free_in_bytes": free,
            "used_in_bytes": used,
            "free_percent": percent(free, total),
            "used_percent": percent(used, total),
        },
    })
}

fn process(reports: &[&Report]) -> Value {
    let cpu: u64 = figures(reports, "/process/cpu/percent").sum();
    let open: Vec<u64> = figures(reports, "/process/open_file_descriptors").collect();
    let mut out = json!({"cpu": {"percent": cpu}});
    if let (Some(min), Some(max)) = (open.iter().min(), open.iter().max()) {
        let avg = open.iter().sum::<u64>() / open.len() as u64;
        out["open_file_descriptors"] = json!({"min": min, "max": max, "avg": avg});
    }
    out
}

fn fs(reports: &[&Report]) -> Value {
    let sum = |name: &str| figures(reports, &format!("/fs/total/{name}")).sum::<u64>();
    json!({
        "total_in_bytes": sum("total_in_bytes"),
        "free_in_bytes": sum("free_in_bytes"),
        "available_in_bytes": sum("available_in_bytes"),
        "cache_reserved_in_bytes": 0,
    })
}
