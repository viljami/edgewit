//! The top searches of the windows that ended, in an index for each day (ADR 0454), as `exporter.type: local_index` asks.
//! Each node writes its own once a window has ended; [`read`] finds them again. The names are OpenSearch's:
//! `top_queries-2026.12.28-` and five digits, which are a hash of the day.

use std::{collections::BTreeMap, sync::Arc, time::Duration};

use axum::http::Method;
use edgewit_core::date_render;
use edgewit_security::tenancy::java_hash;
use serde_json::{Map, Value, json};

use super::{
    record::{Metric, Record},
    settings::{self, Sink},
};
use crate::{
    cluster::Cluster,
    internal::{self, Failed},
    node::Node,
};

pub(super) mod read;

/// The mappings of an index, OpenSearch's.
const MAPPINGS: &str = include_str!("history/index.json");

/// How often a node looks whether a window has ended.
const EVERY: Duration = Duration::from_secs(5);

/// How many looks lie between two that delete old indices.
const LOOKS: u32 = 720;

pub(super) const DAY: i64 = 86_400_000;

/// Writes the top searches of each window that ends, and deletes the indices that are too old: the manager of a cluster those
/// of all nodes.
pub async fn run(node: Arc<Node>, cluster: Option<Arc<Cluster>>) {
    let mut tick = tokio::time::interval(EVERY);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut looks = Looks {
        done: 0,
        days: settings::days(&node.settings),
    };
    loop {
        tick.tick().await;
        write(&node).await;
        let days = settings::days(&node.settings);
        let old = looks.next(days);
        let is_manager = cluster.as_ref().is_none_or(|cluster| {
            let manager = cluster.manager();
            manager.is_some_and(|manager| manager.id == cluster.local.id)
        });
        if is_manager && let Some(is_all) = old {
            delete_old(&node, days, is_all).await;
        }
    }
}

/// The looks at the windows so far.
struct Looks {
    done: u32,
    /// How many days the indices were kept at the last one.
    days: i64,
}

impl Looks {
    /// Counts one more, with indices to be kept for `days`: whether old ones are deleted now, and if so whether all are, which
    /// a change to 0 days asks for.
    const fn next(&mut self, days: i64) -> Option<bool> {
        let is_new = days != self.days;
        let is_due = is_new || self.done.is_multiple_of(LOOKS);
        self.done = self.done.wrapping_add(1);
        self.days = days;
        if is_due {
            Some(is_new && days == 0)
        } else {
            None
        }
    }
}

/// Writes what has ended since the last time to where the settings say.
async fn write(node: &Node) {
    let ended = node.insights.ended(&node.settings);
    if ended.is_empty() {
        return;
    }
    match settings::sink(&node.settings) {
        Sink::Nowhere => {}
        Sink::Log => {
            for (_, record) in &ended {
                tracing::debug!(target: "query_insights", "{}", record.shown(true));
            }
        }
        Sink::Index => {
            let index = index_of(super::now());
            if let Err(failed) = write_to(node, &index, &ended).await {
                tracing::error!(
                    "cannot write the top searches to [{index}]: {}",
                    failed.reason
                );
            }
        }
    }
}

/// Writes `records`, each once with all metrics that it is among the top ones for.
async fn write_to(
    node: &Node,
    index: &str,
    records: &[(Metric, Arc<Record>)],
) -> Result<(), Failed> {
    let api = node.api.get()?;
    let mappings: Value = serde_json::from_str(MAPPINGS).unwrap_or_default();
    let replicas = json!({"auto_expand_replicas": "0-2"});
    internal::create_index(&api, index, replicas, &mappings).await?;
    let mut found: BTreeMap<&str, (&Record, Map<String, Value>)> = BTreeMap::new();
    for (metric, record) in records {
        let (_, tops) = found
            .entry(record.id.as_str())
            .or_insert_with(|| (record, Map::new()));
        tops.insert(metric.name().to_owned(), json!(true));
    }
    let mut lines = String::new();
    for (id, (record, tops)) in found {
        // Another metric may have a longer window, and come later.
        let mut whole = record.shown(true);
        whole["top_n_query"] = Metric::ALL
            .iter()
            .map(|metric| {
                let name = metric.name();
                (name.to_owned(), json!(tops.contains_key(name)))
            })
            .collect::<Map<_, _>>()
            .into();
        let action = json!({"update": {"_id": id}});
        let change = json!({"doc": {"top_n_query": tops}, "upsert": whole});
        for line in [action, change] {
            lines.push_str(&line.to_string());
            lines.push('\n');
        }
    }
    let path = format!("/{index}/_bulk");
    let answer = internal::send(api, Method::POST, &path, Some(&json!(lines))).await?;
    let items = answer["items"].as_array().into_iter().flatten();
    let mut errors = items.filter_map(|item| item["update"]["error"]["reason"].as_str());
    errors
        .next()
        .map_or(Ok(()), |reason| Err(Failed::without_answer(reason)))
}

/// The index of the day that `millis` is in.
pub(super) fn index_of(millis: i64) -> String {
    let day = date_render::render("yyyy-MM-dd", millis);
    let number = java_hash(&day).rem_euclid(100_000);
    format!("top_queries-{}-{number:05}", day.replace('-', "."))
}

/// The start of the day that `millis` is in.
pub(super) const fn day_of(millis: i64) -> i64 {
    millis - millis.rem_euclid(DAY)
}

/// Deletes the indices of top searches that were made more than `days` days before today, or all of them.
async fn delete_old(node: &Node, days: i64, is_all: bool) {
    let Some(catalog) = node.insights.catalog.get() else {
        return;
    };
    let first = day_of(super::now()) - days * DAY;
    let old: Vec<String> = catalog
        .list()
        .into_iter()
        .filter(|meta| is_all || i64::try_from(meta.creation_date).is_ok_and(|made| made < first))
        .filter(|meta| is_kept(&meta.name, &meta.mappings.render()))
        .map(|meta| meta.name)
        .collect();
    for name in old {
        let Ok(api) = node.api.get() else {
            return;
        };
        match internal::send(api, Method::DELETE, &format!("/{name}"), None).await {
            Ok(_) => tracing::info!("deleted the old top searches in [{name}]"),
            Err(failed) if failed.status == 404 => {}
            Err(failed) => tracing::error!("cannot delete [{name}]: {}", failed.reason),
        }
    }
}

/// Whether the index `name` with these `mappings` is one that top searches are written to, and no other with such a name.
fn is_kept(name: &str, mappings: &Value) -> bool {
    let Some(day) = name
        .strip_prefix("top_queries-")
        .and_then(|rest| rest.get(..10))
    else {
        return false;
    };
    let millis = edgewit_core::java_time::zoned(&format!("{}T00:00:00Z", day.replace('.', "-")));
    millis.is_some_and(|millis| index_of(millis) == name)
        && mappings["_meta"]["query_insights_feature_space"] == "top_n_queries"
}

#[cfg(test)]
mod tests;
