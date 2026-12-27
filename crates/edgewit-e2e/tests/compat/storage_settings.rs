//! The settings that tune how OpenSearch stores, merges, caches and recovers an index: they are checked, stored and
//! shown, but tune nothing in Edgewit. Beside them the settings of the slow logs and of queries, which do work.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    refused_definitions,
};

/// A value for each setting that is not its default.
const GIVEN: &[(&str, &str)] = &[
    ("index.allocation.max_retries", "1"),
    ("index.analyze.max_token_count", "5"),
    ("index.auto_force_merge.enabled", "true"),
    ("index.bulk.adaptive_shard_selection.enabled", "false"),
    ("index.check_pending_flush.enabled", "true"),
    ("index.compound_format", "1"),
    ("index.fielddata.cache", "none"),
    ("index.flush_after_merge", "5mb"),
    ("index.force_memory_term_dictionary", "true"),
    ("index.format", "1"),
    ("index.gc_deletes", "5s"),
    ("index.indexing.slowlog.level", "WARN"),
    ("index.indexing.slowlog.reformat", "false"),
    ("index.indexing.slowlog.source", "7"),
    ("index.indexing.slowlog.threshold.index.debug", "11s"),
    ("index.indexing.slowlog.threshold.index.info", "12s"),
    ("index.indexing.slowlog.threshold.index.trace", "13s"),
    ("index.indexing.slowlog.threshold.index.warn", "14s"),
    ("index.load_fixed_bitset_filters_eagerly", "true"),
    ("index.mapper.dynamic", "false"),
    ("index.merge.log_byte_size_policy.max_merge_segment", "5mb"),
    (
        "index.merge.log_byte_size_policy.max_merge_segment_forced_merge",
        "5mb",
    ),
    ("index.merge.log_byte_size_policy.max_merged_docs", "1"),
    ("index.merge.log_byte_size_policy.merge_factor", "5"),
    ("index.merge.log_byte_size_policy.min_merge", "5mb"),
    ("index.merge.log_byte_size_policy.no_cfs_ratio", "1"),
    ("index.merge.policy", "default"),
    ("index.merge.policy.deletes_pct_allowed", "5"),
    ("index.merge.policy.expunge_deletes_allowed", "1"),
    ("index.merge.policy.floor_segment", "5mb"),
    ("index.merge.policy.max_merge_at_once", "5"),
    ("index.merge.policy.max_merged_segment", "5mb"),
    ("index.merge.policy.reclaim_deletes_weight", "1"),
    ("index.merge.policy.segments_per_tier", "5"),
    ("index.merge.scheduler.auto_throttle", "true"),
    ("index.merge.scheduler.max_force_merge_mb_per_sec", "1"),
    ("index.merge.scheduler.max_merge_count", "5"),
    ("index.merge.scheduler.max_thread_count", "1"),
    ("index.merge_on_flush.enabled", "true"),
    ("index.merge_on_flush.max_full_flush_merge_wait_time", "5s"),
    ("index.merge_on_flush.policy", "default"),
    ("index.optimize_doc_id_lookup.fuzzy_set.enabled", "true"),
    (
        "index.optimize_doc_id_lookup.fuzzy_set.false_positive_probability",
        "0.3",
    ),
    ("index.periodic_flush_interval", "5s"),
    ("index.queries.cache.enabled", "true"),
    ("index.query.max_nested_depth", "5"),
    ("index.query.parse.allow_unmapped_fields", "false"),
    ("index.query_string.lenient", "true"),
    ("index.requests.cache.enable", "true"),
    ("index.search.concurrent.max_slice_count", "1"),
    ("index.search.concurrent_segment_search.enabled", "true"),
    ("index.search.concurrent_segment_search.mode", "none"),
    ("index.search.idle.after", "5s"),
    (
        "index.segment_replication.publish_referenced_segments_interval",
        "5s",
    ),
    ("index.shard.check_on_startup", "true"),
    ("index.soft_deletes.enabled", "true"),
    ("index.soft_deletes.retention.operations", "1"),
    ("index.soft_deletes.retention_lease.period", "5s"),
    ("index.store.fs.fs_lock", "native"),
    ("index.store.hybrid.nio.extensions", "1"),
    ("index.store.preload", "1"),
    ("index.store.stats_refresh_interval", "5s"),
    ("index.store.type", "niofs"),
    ("index.translog.batch_append.enabled", "true"),
    ("index.translog.batch_append.max_operations", "1"),
    ("index.translog.batch_append.max_size", "5mb"),
    ("index.translog.flush_threshold_size", "5mb"),
    ("index.translog.generation_threshold_size", "5mb"),
    ("index.translog.read_forward", "true"),
    ("index.translog.retention.age", "5s"),
    ("index.translog.retention.size", "5mb"),
    ("index.unreferenced_file_cleanup.enabled", "true"),
    ("index.use_compound_file", "true"),
    ("index.warmer.enabled", "true"),
    ("index.write.wait_for_active_shards", "0"),
];

/// Their defaults depend on the processors of OpenSearch's machine.
const OF_THE_MACHINE: [&str; 3] = [
    "index.merge.scheduler.max_merge_count",
    "index.merge.scheduler.max_thread_count",
    "index.search.concurrent.max_slice_count",
];

/// Those that are fixed when an index is made.
const FINAL: [&str; 2] = ["index.format", "index.soft_deletes.enabled"];

/// The error with its causes; nothing when there is none.
fn told(answer: &Value) -> String {
    let error = answer.get("error");
    error.map(refused_definitions::told).unwrap_or_default()
}

/// Edgewit's own tests hold its parser against the same lists: a setting, a value, and the error or nothing.
#[rstest]
#[case::storage(include_str!("../../../edgewit-core/src/settings/storage/tests/values.json"))]
#[case::slow_logs(include_str!("../../../edgewit-core/src/settings/slow_logs/tests/values.json"))]
#[case::queries(include_str!("../../../edgewit-core/src/settings/queries/tests/values.json"))]
#[tokio::test]
async fn values_are_checked(#[case] values: &str) {
    let path = format!("/_component_template/{}", unique_name("storage-values"));
    let values: Vec<[String; 3]> = serde_json::from_str(values).unwrap();
    let mut others = Vec::new();
    for [key, value, expected] in &values {
        let body = json!({"template": {"settings": {key: value}}}).to_string();
        let (_, answer) = call("PUT", &path, Some(&body)).await;
        let shown = told(&answer);
        if shown != *expected {
            others.push(format!("{key}: {value}\n  {expected}\n  {shown}"));
        }
    }
    call("DELETE", &path, None).await;
    assert!(others.is_empty(), "{}", others.join("\n"));
}

/// What Lucene refuses when it makes the index.
#[rstest]
#[case::soft_deletes("index.soft_deletes.enabled", "false")]
#[case::no_floor("index.merge.policy.floor_segment", "0")]
#[case::floor_below_zero("index.merge.policy.floor_segment", "-1")]
#[case::segment_below_zero("index.merge.policy.max_merged_segment", "-1")]
#[case::more_than_all("index.merge.policy.expunge_deletes_allowed", "100.5")]
#[tokio::test]
async fn refused_at_creation(#[case] key: &str, #[case] value: &str) {
    let path = format!("/{}", unique_name("storage-refused"));
    let body = json!({"settings": {key: value}}).to_string();
    let (status, answer) = call("PUT", &path, Some(&body)).await;
    assert_eq!(status, 400, "{answer}");
    let name = format!("refused_at_creation@{key}={value}");
    insta::assert_snapshot!(name, told(&answer));
}

fn only_given(settings: &Value) -> Map<String, Value> {
    let known = |(key, _): &(&str, &str)| Some(((*key).to_owned(), settings.get(*key)?.clone()));
    GIVEN.iter().filter_map(known).collect()
}

#[tokio::test]
async fn settings_are_kept_and_shown() {
    let name = unique_name("storage-settings");
    let body: Map<String, Value> = GIVEN
        .iter()
        .map(|(key, value)| ((*key).to_owned(), json!(value)))
        .collect();
    put_index(&name, Some(&json!({"settings": body}))).await;
    let path = format!("/{name}/_settings");
    let flat = ok("GET", &format!("{path}?flat_settings=true"), None).await;
    let mut nested = ok("GET", &path, None).await;
    delete_index_quietly(&name).await;

    let given = Value::Object(body);
    assert_eq!(only_given(&flat[&name]["settings"]), only_given(&given));
    let nested = nested[&name]["settings"]["index"].take();
    let part = |name: &str| (name.to_owned(), nested[name].clone());
    let parts: Map<String, Value> = ["merge", "store", "translog"]
        .map(part)
        .into_iter()
        .collect();
    insta::assert_json_snapshot!("settings_are_kept_and_shown", parts);
}

/// Which settings change while the index is open or closed, and what they go back to.
#[tokio::test]
async fn settings_change_and_go_back() {
    let name = unique_name("storage-updates");
    put_index(&name, None).await;
    let path = format!("/{name}/_settings");
    let with_defaults = format!("{path}?flat_settings=true&include_defaults=true");
    let uuid = ok("GET", &path, None).await[&name]["settings"]["index"]["uuid"].clone();
    let uuid = uuid.as_str().unwrap();
    let mut shown = Vec::new();
    for state in ["open", "closed"] {
        if state == "closed" {
            ok("POST", &format!("/{name}/_close"), None).await;
        }
        for (key, value) in GIVEN {
            let body = json!({*key: value}).to_string();
            let (_, answer) = call("PUT", &path, Some(&body)).await;
            if answer.get("error").is_some() {
                let refused = told(&answer).replace(&name, "INDEX").replace(uuid, "UUID");
                shown.push(format!("{state} {key}: {refused}"));
            }
        }
    }
    let set = ok("GET", &with_defaults, None).await;
    for (key, _) in GIVEN.iter().filter(|(key, _)| !FINAL.contains(key)) {
        ok("PUT", &path, Some(&json!({*key: null}).to_string())).await;
    }
    let reset = ok("GET", &with_defaults, None).await;
    delete_index_quietly(&name).await;

    insta::assert_snapshot!("settings_change_and_go_back", shown.join("\n"));
    let kept = only_given(&set[&name]["settings"]).len();
    assert_eq!(kept, GIVEN.len() - FINAL.len());
    let mut defaults = only_given(&reset[&name]["defaults"]);
    defaults.retain(|key, _| !OF_THE_MACHINE.contains(&key.as_str()));
    insta::assert_json_snapshot!("settings_change_and_go_back-defaults", defaults);
}
