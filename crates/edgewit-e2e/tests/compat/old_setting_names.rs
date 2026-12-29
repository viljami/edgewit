//! Settings under their names of Open Distro (ADR 0460).

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{ok, refused},
    cluster_settings,
};

const SETTINGS: &str = "/_cluster/settings";
const OLD: &str = "opendistro.alerting.input_timeout";
const NEW: &str = "plugins.alerting.input_timeout";

/// Sets the persistent settings, and answers what the old and the new name are then: what is set, and with the defaults.
async fn after(settings: &Value) -> Value {
    let body = json!({"persistent": settings}).to_string();
    ok("PUT", SETTINGS, Some(&body)).await;
    let path = format!("{SETTINGS}?flat_settings=true&include_defaults=true");
    let shown = ok("GET", &path, None).await;
    let of = |name: &str| json!([shown["persistent"][name], shown["defaults"][name]]);
    json!([of(OLD), of(NEW)])
}

#[tokio::test]
async fn a_setting_has_the_value_of_its_old_name_until_it_is_set() {
    let _alone = cluster_settings::lock().await;
    let start = after(&json!({OLD: null, NEW: null})).await;
    let old = after(&json!({OLD: "31s"})).await;
    let both = after(&json!({NEW: "32s"})).await;
    let old_again = after(&json!({NEW: null})).await;
    let new = after(&json!({OLD: null, NEW: "32s"})).await;
    after(&json!({NEW: null})).await;

    assert_eq!(start, json!([[null, "30s"], [null, "30s"]]));
    assert_eq!(old, json!([["31s", null], [null, "31s"]]));
    assert_eq!(both, json!([["31s", null], ["32s", null]]));
    assert_eq!(old_again, old);
    assert_eq!(new, json!([[null, "30s"], ["32s", null]]));
}

#[tokio::test]
async fn old_names_are_described_with_their_defaults() {
    let names = [
        "alerting.action_throttle_max_value",
        "alerting.alert_history_enabled",
        "alerting.alert_history_max_age",
        "alerting.alert_history_max_docs",
        "alerting.alert_history_retention_period",
        "alerting.alert_history_rollover_period",
        "alerting.filter_by_backend_roles",
        "alerting.input_timeout",
        "alerting.monitor.max_monitors",
        "index_state_management.enabled",
        "index_state_management.history.enabled",
        "index_state_management.history.max_age",
        "index_state_management.history.max_docs",
        "index_state_management.history.number_of_replicas",
        "index_state_management.history.number_of_shards",
        "index_state_management.history.rollover_check_period",
        "index_state_management.history.rollover_retention_period",
        "index_state_management.job_interval",
        "index_state_management.restricted_index_pattern",
        "rollup.enabled",
        "rollup.search.enabled",
    ];
    let names = names.map(|name| format!("opendistro.{name}"));
    let path = format!("{SETTINGS}/_describe?settings={}", names.join(","));
    let described = ok("GET", &path, None).await;
    insta::assert_json_snapshot!("old_setting_names_described", described);
}

#[rstest]
#[case::length(
    OLD,
    "x",
    "failed to parse setting [opendistro.alerting.input_timeout] with value [x] as a time value: unit is missing or \
     unrecognized"
)]
#[case::boolean(
    "opendistro.rollup.enabled",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::number(
    "opendistro.index_state_management.job_interval",
    "0",
    "Failed to parse value [0] for setting [opendistro.index_state_management.job_interval] must be >= 1"
)]
#[tokio::test]
async fn a_value_that_cannot_be_is_refused(
    #[case] name: &str,
    #[case] value: &str,
    #[case] reason: &str,
) {
    let body = json!({"persistent": {name: value}}).to_string();
    let answer = refused("PUT", SETTINGS, Some(&body)).await;
    assert_eq!(
        answer,
        (
            400,
            "illegal_argument_exception".to_owned(),
            reason.to_owned()
        )
    );
}
