//! The settings of alerting, index policies, rollups, notifications, snapshots and copies from a remote (ADR 0448), as far as they can be tried on a server
//! that other tests use at the same time: `edgewit/tests/plugin_limits` has the others.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    alerting::created,
    call::{ok, refused},
    cluster_settings,
    index::{delete_index_quietly, unique_name},
};

const NOT_A_NUMBER: &str = "Failed to parse value [{value}] for setting [{name}]";
const NOT_A_BOOLEAN: &str =
    "Failed to parse value [{value}] as only [true] or [false] are allowed.";
const NO_UNIT: &str = "failed to parse setting [{name}] with value [{value}] as a time value: unit is missing or \
                       unrecognized";

#[rstest]
#[case::no_retry(
    "reindex.remote.retry.max_count",
    "0",
    "Failed to parse value [0] for setting [{name}] must be >= 1"
)]
#[case::many_retries(
    "reindex.remote.retry.max_count",
    "101",
    "Failed to parse value [101] for setting [{name}] must be <= 100"
)]
#[case::a_short_pause(
    "reindex.remote.retry.initial_backoff",
    "1ms",
    "failed to parse value [1ms] for setting [{name}], must be >= [50ms]"
)]
#[case::a_long_pause(
    "reindex.remote.retry.initial_backoff",
    "6s",
    "failed to parse value [6s] for setting [{name}], must be <= [5000ms]"
)]
#[case::disks_measured_too_often(
    "cluster.info.update.interval",
    "5s",
    "failed to parse value [5s] for setting [{name}], must be >= [10s]"
)]
#[case::a_pause_without_unit("reindex.remote.retry.initial_backoff", "x", NO_UNIT)]
#[case::monitors("plugins.alerting.monitor.max_monitors", "x", NOT_A_NUMBER)]
#[case::triggers(
    "plugins.alerting.monitor.max_triggers",
    "-1",
    "Failed to parse value [-1] for setting [{name}] must be >= 0"
)]
#[case::many_triggers(
    "plugins.alerting.monitor.max_triggers",
    "51",
    "Failed to parse value [51] for setting [{name}] must be <= 50"
)]
#[case::throttle("plugins.alerting.action_throttle_max_value", "5", NO_UNIT)]
#[case::messages(
    "plugins.alerting.max_actionable_alert_count",
    "-2",
    "Failed to parse value [-2] for setting [{name}] must be >= -1"
)]
#[case::patience("plugins.alerting.input_timeout", "5", NO_UNIT)]
#[case::history("plugins.alerting.alert_history_enabled", "x", NOT_A_BOOLEAN)]
#[case::alerts_kept("plugins.alerting.alert_history_retention_period", "5", NO_UNIT)]
#[case::findings_kept("plugins.alerting.finding_history_retention_period", "5", NO_UNIT)]
#[case::comments_kept("plugins.alerting.comments_history_retention_period", "5", NO_UNIT)]
#[case::alerts_that_fill_an_index("plugins.alerting.alert_history_max_docs", "x", NOT_A_NUMBER)]
#[case::findings_that_fill_an_index(
    "plugins.alerting.alert_finding_max_docs",
    "-1",
    "Failed to parse value [-1] for setting [{name}] must be >= 0"
)]
#[case::comments_that_fill_an_index(
    "plugins.alerting.comments_history_max_docs",
    "-1",
    "Failed to parse value [-1] for setting [{name}] must be >= 0"
)]
#[case::age_of_alerts("plugins.alerting.alert_history_max_age", "5", NO_UNIT)]
#[case::age_of_findings("plugins.alerting.finding_history_max_age", "5", NO_UNIT)]
#[case::age_of_comments("plugins.alerting.comments_history_max_age", "5", NO_UNIT)]
#[case::look_at_alerts("plugins.alerting.alert_history_rollover_period", "5", NO_UNIT)]
#[case::look_at_findings("plugins.alerting.alert_finding_rollover_period", "5", NO_UNIT)]
#[case::look_at_comments("plugins.alerting.comments_history_rollover_period", "5", NO_UNIT)]
#[case::findings_enabled("plugins.alerting.alert_finding_enabled", "x", NOT_A_BOOLEAN)]
#[case::other_clusters(
    "plugins.alerting.cross_cluster_monitoring_enabled",
    "x",
    NOT_A_BOOLEAN
)]
#[case::teams("plugins.alerting.filter_by_backend_roles", "x", NOT_A_BOOLEAN)]
#[case::strategy(
    "plugins.alerting.filter_by_backend_roles_access_strategy",
    "some",
    "Setting value must be one of [[all, exact, intersect]]"
)]
#[case::teams_of_policies("plugins.index_management.filter_by_backend_roles", "x", NOT_A_BOOLEAN)]
#[case::teams_of_snapshots(
    "plugins.snapshot_management.filter_by_backend_roles",
    "x",
    NOT_A_BOOLEAN
)]
#[case::teams_of_channels(
    "opensearch.notifications.general.filter_by_backend_roles",
    "x",
    NOT_A_BOOLEAN
)]
#[case::strategy_of_channels(
    "opensearch.notifications.general.filter_by_backend_roles_access_strategy",
    "some",
    "Setting value must be one of [[all, exact, intersect]]"
)]
#[case::policies("plugins.index_state_management.enabled", "x", NOT_A_BOOLEAN)]
#[case::interval(
    "plugins.index_state_management.job_interval",
    "0",
    "Failed to parse value [0] for setting [{name}] must be >= 1"
)]
#[case::history("plugins.index_state_management.history.enabled", "x", NOT_A_BOOLEAN)]
#[case::its_documents(
    "plugins.index_state_management.history.max_docs",
    "-1",
    "Failed to parse value [-1] for setting [{name}] must be >= 0"
)]
#[case::its_age(
    "plugins.index_state_management.history.max_age",
    "-1",
    "failed to parse value [-1] for setting [{name}], must be >= [0ms]"
)]
#[case::how_often_it_is_looked_at(
    "plugins.index_state_management.history.rollover_check_period",
    "x",
    "failed to parse setting [{name}] with value [x] as a time value: unit is missing or unrecognized"
)]
#[case::how_long_it_is_kept(
    "plugins.index_state_management.history.rollover_retention_period",
    "-1",
    "failed to parse value [-1] for setting [{name}], must be >= [0ms]"
)]
#[case::its_shards(
    "plugins.index_state_management.history.number_of_shards",
    "x",
    "Failed to parse value [x] for setting [{name}]"
)]
#[case::its_replicas(
    "plugins.index_state_management.history.number_of_replicas",
    "x",
    "Failed to parse value [x] for setting [{name}]"
)]
#[case::rollups("plugins.rollup.enabled", "x", NOT_A_BOOLEAN)]
#[case::rollup_searches("plugins.rollup.search.enabled", "x", NOT_A_BOOLEAN)]
#[case::all_jobs("plugins.rollup.search.search_all_jobs", "x", NOT_A_BOOLEAN)]
#[case::tooltips("opensearch.notifications.core.tooltip_support", "x", NOT_A_BOOLEAN)]
#[case::connection(
    "opensearch.notifications.core.http.connection_timeout",
    "5s",
    NOT_A_NUMBER
)]
#[case::answer("opensearch.notifications.core.http.socket_timeout", "x", NOT_A_NUMBER)]
#[case::mail(
    "opensearch.notifications.core.email.size_limit",
    "9999",
    "Failed to parse value [9999] for setting [{name}] must be >= 10000"
)]
#[case::snapshots(
    "snapshot.max_concurrent_operations",
    "0",
    "Failed to parse value [0] for setting [{name}] must be >= 1"
)]
#[case::released("cluster.blocks.create_index.auto_release", "x", NOT_A_BOOLEAN)]
#[case::disk_checks("monitor.fs.health.enabled", "x", NOT_A_BOOLEAN)]
#[case::failed_disk(
    "monitor.fs.health.healthy_timeout_threshold",
    "0ms",
    "failed to parse value [0ms] for setting [{name}], must be >= [1ms]"
)]
#[case::slow_disk(
    "monitor.fs.health.slow_path_logging_threshold",
    "-1",
    "failed to parse value [-1] for setting [{name}], must be >= [1ms]"
)]
#[case::sent_title(
    "opensearch.notifications.send_api.max_title_length",
    "0",
    "Failed to parse value [0] for setting [{name}] must be >= 1"
)]
#[case::sent_text("opensearch.notifications.send_api.max_text_length", "x", NOT_A_NUMBER)]
#[case::sent_files(
    "opensearch.notifications.send_api.allow_html_and_attachments",
    "x",
    NOT_A_BOOLEAN
)]
#[case::headers(
    "opensearch.notifications.core.email.minimum_header_length",
    "x",
    NOT_A_NUMBER
)]
#[tokio::test]
async fn a_value_of_another_kind_is_refused(
    #[case] name: &str,
    #[case] value: &str,
    #[case] reason: &str,
) {
    let settings = cluster_settings::lock().await;
    let body = json!({"persistent": {name: value}}).to_string();
    let answer = refused("PUT", "/_cluster/settings", Some(&body)).await;
    drop(settings);

    let reason = reason.replace("{name}", name).replace("{value}", value);
    let kind = "illegal_argument_exception".to_owned();
    assert_eq!(answer, (400, kind, reason));
}

/// A monitor of `index` with as many triggers as `throttles`, whose messages wait for so many minutes.
fn monitor(index: &str, throttles: &[u32]) -> Value {
    let triggers = throttles.iter().map(|minutes| {
        json!({"query_level_trigger": {
            "name": "t", "severity": "1",
            "condition": {"script": {"source": "ctx.results[0].hits.total.value > 0", "lang": "painless"}},
            "actions": [{"name": "a", "destination_id": "none", "message_template": {"source": "m"},
                "throttle_enabled": true, "throttle": {"value": minutes, "unit": "MINUTES"}}],
        }})
    });
    let triggers: Vec<Value> = triggers.collect();
    json!({
        "type": "monitor", "name": index, "monitor_type": "query_level_monitor", "enabled": false,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": [index], "query": {"query": {"match_all": {}}}}}],
        "triggers": triggers,
    })
}

/// Both limits are above those of the other tests.
#[tokio::test]
async fn a_monitor_keeps_to_the_limits_of_the_settings() {
    const PATH: &str = "/_plugins/_alerting/monitors";
    const TRIGGERS: &str = "plugins.alerting.monitor.max_triggers";
    const THROTTLE: &str = "plugins.alerting.action_throttle_max_value";
    let index = unique_name("plugin-settings-monitor");
    ok("PUT", &format!("/{index}"), None).await;

    let settings = cluster_settings::lock().await;
    cluster_settings::set(TRIGGERS, &json!(11)).await;
    cluster_settings::set(THROTTLE, &json!("2d")).await;
    let fits = created("POST", PATH, &monitor(&index, &[2880; 11])).await;
    let mut answers = Vec::new();
    for throttles in [&[1; 12][..], &[2881]] {
        let body = monitor(&index, throttles).to_string();
        answers.push(refused("POST", PATH, Some(&body)).await);
    }
    for name in [TRIGGERS, THROTTLE] {
        cluster_settings::set(name, &Value::Null).await;
    }
    drop(settings);

    let id = fits["_id"].as_str().expect("an id");
    ok("DELETE", &format!("{PATH}/{id}"), None).await;
    delete_index_quietly(&index).await;
    let expected = [
        "The current cluster settings only allow up to 11 triggers per monitor.",
        "Can only set throttle period less than or equal to 2d",
    ];
    let reasons: Vec<&str> = answers
        .iter()
        .map(|(_, _, reason)| reason.as_str())
        .collect();
    assert_eq!(reasons, expected);
}

#[tokio::test]
async fn a_restricted_index_gets_no_policy() {
    const PATTERN: &str = "plugins.index_state_management.restricted_index_pattern";
    let name = unique_name("plugin-settings-policy");
    let policy = json!({"policy": {
        "description": "", "default_state": "s", "states": [{"name": "s", "actions": [], "transitions": []}],
    }});
    created("PUT", &format!("/_plugins/_ism/policies/{name}"), &policy).await;
    let indices = [format!("{name}-kept"), format!("{name}-free")];
    for index in &indices {
        ok("PUT", &format!("/{index}"), None).await;
    }

    let settings = cluster_settings::lock().await;
    cluster_settings::set(PATTERN, &json!(format!(".*{name}-k.*"))).await;
    let body = json!({"policy_id": name}).to_string();
    let path = format!("/_plugins/_ism/add/{}", indices.join(","));
    let answer = ok("POST", &path, Some(&body)).await;
    cluster_settings::set(PATTERN, &Value::Null).await;
    drop(settings);

    for index in &indices {
        delete_index_quietly(index).await;
    }
    ok("DELETE", &format!("/_plugins/_ism/policies/{name}"), None).await;
    assert_eq!(answer["updated_indices"], 1, "{answer}");
    let failed = &answer["failed_indices"][0];
    let why = "Matches restricted index pattern defined in the cluster setting";
    assert_eq!(
        (&failed["index_name"], &failed["reason"]),
        (&json!(indices[0]), &json!(why))
    );
}
