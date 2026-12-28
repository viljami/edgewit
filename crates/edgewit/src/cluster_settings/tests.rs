use rstest::rstest;
use serde_json::json;

use super::*;

fn flat(value: &Value) -> Map<String, Value> {
    let mut out = Map::new();
    flatten("", value, &mut out);
    out
}

#[test]
fn nested_and_dotted_names_flatten_alike() {
    assert_eq!(
        flat(
            &json!({"cluster": {"routing.allocation": {"enable": "none"}}, "search.max_buckets": 10})
        ),
        flat(&json!({"cluster.routing.allocation.enable": "none", "search": {"max_buckets": 10}}))
    );
}

#[test]
fn flat_settings_nest_by_their_dotted_names() {
    let settings = flat(&json!({
        "cluster.routing.allocation.enable": "none",
        "cluster.max_shards_per_node": "10",
    }));
    assert_eq!(
        shape(&settings, false),
        json!({"cluster": {"max_shards_per_node": "10", "routing": {"allocation": {"enable": "none"}}}})
    );
    assert_eq!(shape(&settings, true), Value::Object(settings));
}

#[test]
fn values_are_kept_as_text_and_null_removes() {
    let changes = changes(
        &json!({"persistent": {"search.max_buckets": 100, "action.destructive_requires_name": null}}),
        "persistent",
    )
    .unwrap();
    assert_eq!(
        Value::Object(changes.clone()),
        json!({"search.max_buckets": "100", "action.destructive_requires_name": null})
    );
    let mut values = flat(&json!({"action.destructive_requires_name": "true"}));
    apply(&mut values, &changes);
    assert_eq!(Value::Object(values), json!({"search.max_buckets": "100"}));
}

#[rstest]
#[case::unknown(json!({"transient": {"cluster.nope": 1}}), "transient", "transient setting [cluster.nope], not recognized")]
#[case::not_a_bool(json!({"persistent": {"action.destructive_requires_name": "yes"}}), "persistent", "Failed to parse value [yes] as only [true] or [false] are allowed.")]
#[case::not_there(json!({"persistent": {"plugins.ml_commons.model_access_control_enabled": true}}), "persistent", "[plugins.ml_commons.model_access_control_enabled] cannot be true: Edgewit does not limit who may use a connector or a model")]
#[case::not_a_bool_either(json!({"persistent": {"plugins.ml_commons.model_access_control_enabled": "x"}}), "persistent", "Failed to parse value [x] as only [true] or [false] are allowed.")]
#[case::below_minimum(json!({"persistent": {"cluster.max_shards_per_node": 0}}), "persistent", "Failed to parse value [0] for setting [cluster.max_shards_per_node] must be >= 1")]
#[case::above_maximum(json!({"persistent": {"plugins.ml_commons.memory.retention_job_interval_hours": 169}}), "persistent", "Failed to parse value [169] for setting [plugins.ml_commons.memory.retention_job_interval_hours] must be <= 168")]
#[case::not_a_number(json!({"persistent": {"search.max_buckets": "many"}}), "persistent", "Failed to parse value [many] for setting [search.max_buckets]")]
#[case::not_a_fraction(json!({"persistent": {"cluster.routing.weighted.default_weight": "x"}}), "persistent", "Failed to parse value [x] for setting [cluster.routing.weighted.default_weight]")]
#[case::a_fraction_below_minimum(json!({"persistent": {"cluster.routing.weighted.default_weight": 0.9}}), "persistent", "Failed to parse value [0.9] for setting [cluster.routing.weighted.default_weight] must be >= 1.0")]
#[case::not_an_option(json!({"persistent": {"cluster.routing.allocation.enable": "some"}}), "persistent", "Illegal allocation.enable value [SOME]")]
#[case::not_a_rebalance_option(json!({"persistent": {"cluster.routing.rebalance.enable": "x"}}), "persistent", "Illegal rebalance.enable value [X]")]
#[case::no_grouping(json!({"persistent": {"search.insights.top_queries.grouping.group_by": "x"}}), "persistent", "Invalid grouping type [x], type should be one of [NONE, SIMILARITY]")]
#[case::no_filter(json!({"persistent": {"search.insights.top_queries.filter_by_mode": "x"}}), "persistent", "Invalid filter_by_mode value: [x]. Valid values are: none, username, backend_roles")]
#[case::no_exporter(json!({"persistent": {"search.insights.top_queries.exporter.type": "x"}}), "persistent", "Invalid exporter type [x], type should be one of [none, debug, local_index]")]
#[case::blank_index(json!({"persistent": {"search.insights.top_queries.excluded_indices": ["a", " "]}}), "persistent", "Excluded index name cannot be blank.")]
#[case::index_in_capitals(json!({"persistent": {"search.insights.top_queries.excluded_indices": "a,B"}}), "persistent", "Index name must be lowercase.")]
#[case::no_strategy(json!({"persistent": {"plugins.alerting.filter_by_backend_roles_access_strategy": "x"}}), "persistent", "Setting value must be one of [[all, exact, intersect]]")]
#[case::written_otherwise(json!({"persistent": {"opensearch.observability.access.filterBy": "USER"}}), "persistent", "Failed to parse value [USER] for setting [opensearch.observability.access.filterBy], must be one of [NoFilter, User, Roles, BackendRoles]")]
#[case::not_a_watermark(json!({"persistent": {"cluster.routing.allocation.disk.watermark.low": "lots"}}), "persistent", "failed to parse setting [cluster.routing.allocation.disk.watermark.low] with value [lots] as a size in bytes: unit is missing or unrecognized")]
#[case::not_a_time(json!({"persistent": {"search.default_search_timeout": "zz"}}), "persistent", "failed to parse setting [search.default_search_timeout] with value [zz] as a time value: unit is missing or unrecognized")]
fn refused(#[case] body: Value, #[case] section: &str, #[case] reason: &str) {
    let err = changes(&body, section).unwrap_err().body();
    let text = err["error"]["reason"].as_str().unwrap();
    assert_eq!(text, reason);
}

#[test]
fn persistent_settings_survive_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::load(dir.path()).unwrap();
    assert!(store.values().persistent.is_empty());
    let bytes = serde_json::to_vec(&json!({"search.max_buckets": "7"})).unwrap();
    edgewit_core::atomic_file::write(dir.path(), FILE, &bytes).unwrap();
    let reloaded = Store::load(dir.path()).unwrap();
    assert_eq!(
        Value::Object(reloaded.values().persistent),
        json!({"search.max_buckets": "7"})
    );
}

#[rstest]
#[case::defaults(json!({}), None)]
#[case::low_over_the_default_high(json!({"cluster.routing.allocation.disk.watermark.low": "92%"}), Some("low disk watermark [92%] more than high disk watermark [90%]"))]
#[case::bytes_beside_default_shares(json!({"cluster.routing.allocation.disk.watermark.low": "10gb"}), Some("unable to consistently parse [cluster.routing.allocation.disk.watermark.low=10gb], [cluster.routing.allocation.disk.watermark.high=90%], and [cluster.routing.allocation.disk.watermark.flood_stage=95%] as percentage or bytes"))]
#[case::all_bytes(json!({"cluster.routing.allocation.disk.watermark.low": "10gb", "cluster.routing.allocation.disk.watermark.high": "5gb", "cluster.routing.allocation.disk.watermark.flood_stage": "1gb"}), None)]
fn watermarks_are_checked_together(#[case] persistent: Value, #[case] reason: Option<&str>) {
    let values = Values {
        persistent: flat(&persistent),
        transient: Map::new(),
    };
    let refused = values.check_watermarks().err().map(OpenSearchError::body);
    let text = refused
        .as_ref()
        .map(|body| body["error"]["reason"].as_str().unwrap());
    assert_eq!(text, reason);
}

#[rstest]
#[case::exclude_name("cluster.routing.allocation.exclude._name", true)]
#[case::require_attribute("cluster.routing.allocation.require.zone", true)]
#[case::include_ip("cluster.routing.allocation.include._ip", true)]
#[case::other_group("cluster.routing.allocation.prefer._name", false)]
#[case::no_attribute("cluster.routing.allocation.exclude.", false)]
fn allocation_filters_are_cluster_settings(#[case] name: &str, #[case] known: bool) {
    let body = json!({ "persistent": { name: "n1,n2" } });
    assert_eq!(changes(&body, "persistent").is_ok(), known);
}

#[rstest]
#[case::attributes("cluster.routing.allocation.awareness.attributes", json!("zone,rack"), true)]
#[case::attributes_as_array("cluster.routing.allocation.awareness.attributes", json!(["zone"]), true)]
#[case::forced_values("cluster.routing.allocation.awareness.force.zone.values", json!("a,b"), true)]
#[case::forced_without_values("cluster.routing.allocation.awareness.force.zone", json!("a"), false)]
fn awareness_is_a_cluster_setting(#[case] name: &str, #[case] value: Value, #[case] known: bool) {
    let body = json!({ "persistent": { name: value } });
    assert_eq!(changes(&body, "persistent").is_ok(), known);
}

#[test]
fn settings_are_listed_by_prefix_transient_over_persistent() {
    let store = Store::default();
    {
        let mut values = store.values.lock().unwrap();
        values.persistent = flat(&json!({
            "cluster.routing.allocation.exclude._name": "n1",
            "cluster.routing.allocation.require.zone": "a",
            "search.max_buckets": "10",
        }));
        values.transient = flat(&json!({"cluster.routing.allocation.exclude._name": "n2"}));
    }
    assert_eq!(
        store.starting_with("cluster.routing.allocation."),
        [
            (
                "cluster.routing.allocation.exclude._name".to_owned(),
                "n2".to_owned()
            ),
            (
                "cluster.routing.allocation.require.zone".to_owned(),
                "a".to_owned()
            ),
        ]
    );
}

#[test]
fn a_recovery_rate_kept_by_an_older_release_is_dropped() {
    let dir = tempfile::tempdir().unwrap();
    let kept =
        json!({"indices.recovery.max_bytes_per_sec": "100mb", "cluster.blocks.read_only": "true"});
    std::fs::write(dir.path().join(FILE), kept.to_string()).unwrap();
    let store = Store::load(dir.path()).unwrap();
    assert_eq!(
        Value::Object(store.flat()),
        json!({"cluster.blocks.read_only": "true"})
    );
    assert!(store.guards().read_only);
}

#[test]
fn published_transient_settings_replace_the_nodes_own() {
    let store = Store::default();
    store.set_transient(&flat(&json!({"cluster.max_shards_per_node": "7"})));
    assert_eq!(store.max_shards_per_node(), 7);
    store.set_transient(&Map::new());
    assert_eq!(store.max_shards_per_node(), 1000);
}

#[test]
fn a_list_of_expressions_is_kept_as_a_list() {
    let name = "plugins.ml_commons.trusted_connector_endpoints_regex";
    let settings = |value: Value| json!({"persistent": {name: value}});
    let kept = changes(&settings(json!("a, b")), "persistent").unwrap();
    assert_eq!(kept[name], json!(["a", "b"]));
    let removed = changes(&settings(Value::Null), "persistent").unwrap();
    assert_eq!(removed[name], Value::Null);
    assert!(changes(&settings(json!(["("])), "persistent").is_err());
}

#[rstest]
#[case::prefix(json!({"cluster.routing.*": null}), &["cluster.max_shards_per_node"])]
#[case::all(json!({"*": null}), &[])]
#[case::one(json!({"cluster.max_shards_per_node": null}), &["cluster.routing.allocation.exclude._name", "cluster.routing.allocation.include._name"])]
#[case::nothing_fits(json!({"indices.*": null}), &["cluster.max_shards_per_node", "cluster.routing.allocation.exclude._name", "cluster.routing.allocation.include._name"])]
#[case::and_set_again(json!({"cluster.*": null, "cluster.max_shards_per_node": 5}), &["cluster.max_shards_per_node"])]
#[case::set_before_the_star(json!({"cluster.max_shards_per_node*": null, "cluster.max_shards_per_node": 5}), &["cluster.max_shards_per_node", "cluster.routing.allocation.exclude._name", "cluster.routing.allocation.include._name"])]
fn a_pattern_removes_settings(#[case] body: Value, #[case] left: &[&str]) {
    let mut values = flat(&json!({
        "cluster.max_shards_per_node": "7", "cluster.routing.allocation.exclude._name": "a",
        "cluster.routing.allocation.include._name": "b",
    }));
    let changes = changes(&json!({"persistent": body}), "persistent").unwrap();
    apply(&mut values, &changes);
    assert_eq!(values.keys().collect::<Vec<_>>(), left);
}

#[test]
fn a_pattern_has_no_value() {
    let body = json!({"persistent": {"cluster.*": 1}});
    let refused = changes(&body, "persistent").unwrap_err();
    assert_eq!(
        refused.reason(),
        "persistent setting [cluster.*], not recognized"
    );
}
