use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn group() -> Group {
    let body = json!({
        "name": "a", "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.1},
        "settings": {"search.max_buckets": 5, "override_request_values": true}, "throttling": {"by": "role", "node_limit": 1},
    });
    let asked = Asked::read(&body).expect("a body");
    Group::new(asked, "id".to_owned(), 1).expect("a group")
}

/// OpenSearch answers what is missing with a 500 and the same words.
#[rstest]
#[case::no_name(json!({}), "WorkloadGroup.name can't be null")]
#[case::no_limits(json!({"name": "b", "resiliency_mode": "soft"}), "WorkloadGroup.resourceLimits can't be null")]
#[case::no_mode(
    json!({"name": "b", "resource_limits": {"cpu": 0.1}}),
    "WorkloadGroup.resiliencyMode can't be null"
)]
#[case::empty_limits(
    json!({"name": "b", "resiliency_mode": "soft", "resource_limits": {}}),
    "WorkloadGroup.resourceLimits should at least have 1 resource limit"
)]
#[case::empty_name(
    json!({"name": "", "resiliency_mode": "soft", "resource_limits": {"cpu": 0.1}}),
    "WorkloadGroup.name shouldn't be null, empty or more than 50 chars long"
)]
#[case::throttling(
    json!({"name": "b", "resiliency_mode": "soft", "resource_limits": {"cpu": 0.1}, "throttling": {"by": "role"}}),
    "throttling.node_limit or throttling.shared_limit is required when throttling.by is set; set throttling as null to \
     disable throttling instead"
)]
fn a_group_has_a_name_a_mode_and_limits(#[case] body: Value, #[case] reason: &str) {
    let asked = Asked::read(&body).expect("a body");
    let refused = Group::new(asked, "id".to_owned(), 1).map_err(|refused| refused.reason);
    assert_eq!(refused, Err(reason.to_owned()));
}

#[test]
fn a_name_has_fifty_characters_at_most() {
    assert_eq!(check_name(&"a".repeat(50)), Ok(()));
    assert!(check_name(&"a".repeat(51)).is_err());
}

#[test]
fn a_group_shows_as_opensearch_shows_it() {
    let shown = json!({
        "_id": "id", "name": "a", "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.1},
        "settings": {"search.max_buckets": "5", "override_request_values": "true"},
        "throttling": {"by": "role", "node_limit": 1}, "updated_at": 1,
    });
    assert_eq!(json!(group()), shown);
    assert_eq!(serde_json::from_value::<Group>(shown).ok(), Some(group()));
}

#[rstest]
#[case::nothing(json!({}), json!({}))]
#[case::name(json!({"name": "b"}), json!({}))]
#[case::mode(json!({"resiliency_mode": "monitor"}), json!({"resiliency_mode": "monitor"}))]
#[case::limits(json!({"resource_limits": {"memory": 0.2}}), json!({"resource_limits": {"cpu": 0.1, "memory": 0.2}}))]
#[case::a_setting_less(
    json!({"settings": {"search.max_buckets": null}}),
    json!({"settings": {"override_request_values": "true"}})
)]
#[case::a_setting_more(
    json!({"settings": {"search.default_search_timeout": "1s"}}),
    json!({"settings": {
        "override_request_values": "true", "search.max_buckets": "5", "search.default_search_timeout": "1s"
    }})
)]
#[case::no_settings(json!({"settings": null}), json!({"settings": {}}))]
#[case::another_limit(json!({"throttling": {"node_limit": 2}}), json!({"throttling": {"by": "role", "node_limit": 2}}))]
#[case::no_throttling(json!({"throttling": {}}), json!({"throttling": null}))]
fn a_change_leaves_the_rest(#[case] body: Value, #[case] changes: Value) {
    let mut expected = json!(group());
    expected["updated_at"] = json!(2);
    for (key, value) in changes.as_object().expect("an object") {
        expected[key] = value.clone();
    }
    if expected["throttling"].is_null() {
        expected
            .as_object_mut()
            .expect("an object")
            .remove("throttling");
    }
    let asked = Asked::read(&body).expect("a body");
    let changed = group().changed(asked, 2).expect("a group");
    assert_eq!(json!(changed), expected);
}

#[rstest]
#[case(Mode::Soft, "SOFT")]
#[case(Mode::Enforced, "ENFORCED")]
#[case(Mode::Monitor, "MONITOR")]
fn modes_have_names(#[case] mode: Mode, #[case] shouted: &str) {
    assert_eq!(mode.shouted(), shouted);
    assert_eq!(Mode::named(&shouted.to_ascii_lowercase()), Ok(mode));
}
