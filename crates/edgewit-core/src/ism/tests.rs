use rstest::rstest;
use serde_json::json;

use super::{ActionKind, Condition, Policy};
use crate::rollover::Condition as RolloverCondition;

fn parse(body: &serde_json::Value) -> Result<Policy, String> {
    Policy::parse("p", body.to_string().as_bytes(), 7).map_err(|err| err.reason)
}

#[test]
fn a_policy_is_parsed_and_rendered_with_the_plugins_defaults() {
    let policy = parse(&json!({"policy": {
        "description": "d",
        "default_state": "hot",
        "states": [
            {"name": "hot", "actions": [{"timeout": "1h", "rollover": {"min_doc_count": 5, "copy_alias": true}}],
             "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "1d"}}, {"state_name": "gone"}]},
            {"name": "gone", "actions": [{"retry": {"count": 1}, "delete": {}}]},
        ],
        "ism_template": {"index_patterns": ["logs-*"]},
    }}))
    .unwrap();
    assert_eq!(
        policy.states[0].transitions[0].conditions,
        Some(Condition::MinRolloverAge("1d".to_owned()))
    );
    assert!(matches!(
        policy.states[1].actions[0].kind,
        ActionKind::Delete
    ));
    assert_eq!(
        policy.render(31),
        json!({
            "policy_id": "p", "description": "d", "last_updated_time": 7, "schema_version": 31,
            "error_notification": null, "default_state": "hot",
            "states": [
                {"name": "hot",
                 "actions": [{"timeout": "1h", "retry": {"count": 3, "backoff": "exponential", "delay": "1m"},
                              "rollover": {"min_doc_count": 5, "copy_alias": true}}],
                 "transitions": [{"state_name": "gone", "conditions": {"min_rollover_age": "1d"}},
                                 {"state_name": "gone"}]},
                {"name": "gone",
                 "actions": [{"retry": {"count": 1, "backoff": "exponential", "delay": "1m"}, "delete": {}}],
                 "transitions": []},
            ],
            "ism_template": [{"index_patterns": ["logs-*"], "priority": 0, "last_updated_time": 7}],
        })
    );
}

#[test]
fn rollover_action_conditions_become_rollover_thresholds() {
    let policy = parse(&json!({"policy": {"description": "d", "default_state": "hot", "states": [{"name": "hot",
        "actions": [{"rollover": {"min_index_age": "1m", "min_doc_count": 2, "min_size": "1kb"}}]}]}}))
    .unwrap();
    let ActionKind::Rollover(rollover) = &policy.states[0].actions[0].kind else {
        panic!("a rollover action");
    };
    assert_eq!(
        rollover.conditions(),
        [
            RolloverCondition::MaxAge {
                text: "1m".to_owned(),
                ms: 60_000
            },
            RolloverCondition::MaxDocs(2),
            RolloverCondition::MaxSize {
                key: "max_size".to_owned(),
                text: "1kb".to_owned(),
                bytes: 1024
            },
        ]
    );
}

#[test]
fn a_snapshot_action_is_parsed_and_rendered() {
    let policy = parse(
        &json!({"policy": {"description": "d", "default_state": "hot", "states": [{"name": "hot",
        "actions": [{"snapshot": {"repository": "backups", "snapshot": "{{ctx.index}}"}}]}]}}),
    )
    .unwrap();
    assert_eq!(policy.states[0].actions[0].name(), "snapshot");
    assert_eq!(
        policy.render(31)["states"][0]["actions"][0]["snapshot"],
        json!({"repository": "backups", "snapshot": "{{ctx.index}}"})
    );
}

#[rstest]
#[case::unsupported_action(
    json!([{"name": "hot", "actions": [{"search_only": {}}]}]),
    "Edgewit does not run the ISM action [search_only]"
)]
#[case::snapshot_without_repository(
    json!([{"name": "hot", "actions": [{"snapshot": {"snapshot": "s"}}]}]),
    "SnapshotAction repository must be specified"
)]
#[case::snapshot_without_name(
    json!([{"name": "hot", "actions": [{"snapshot": {"repository": "r"}}]}]),
    "SnapshotAction snapshot must be specified"
)]
#[case::snapshot_unknown_field(
    json!([{"name": "hot", "actions": [{"snapshot": {"repository": "r", "snapshot": "s", "x": 1}}]}]),
    "Invalid field: [x] found in SnapshotAction."
)]
#[case::cron(
    json!([{"name": "hot", "transitions": [{"state_name": "hot", "conditions": {"cron": {}}}]}]),
    "Invalid schedule document object."
)]
#[case::interval(
    json!([{"name": "hot", "transitions": [
        {"state_name": "hot", "conditions": {"cron": {"interval": {"start_time": 1, "period": 1, "unit": "Days"}}}}
    ]}]),
    "The condition [cron] takes no interval schedule"
)]
#[case::unknown_time_zone(
    json!([{"name": "hot", "transitions": [
        {"state_name": "hot", "conditions": {"cron": {"cron": {"expression": "0 0 * * *", "timezone": "Mars/X"}}}}
    ]}]),
    "Unknown time-zone ID: Mars/X"
)]
#[case::no_time_zone(
    json!([{"name": "hot", "transitions": [
        {"state_name": "hot", "conditions": {"cron": {"cron": {"expression": "0 0 * * *"}}}}
    ]}]),
    "A cron schedule needs a timezone"
)]
#[case::bad_size(
    json!([{"name": "hot", "actions": [{"rollover": {"min_size": "lots"}}]}]),
    "failed to parse setting [min_size] with value [lots] as a size in bytes: unit is missing or unrecognized"
)]
#[case::a_month_as_age(
    json!([{"name": "hot", "actions": [{"rollover": {"min_index_age": "1M"}}]}]),
    "failed to parse setting [min_index_age] with value [1M] as a time value: unit is missing or unrecognized"
)]
#[case::unknown_state_field(json!([{"name": "hot", "x": 1}]), "Invalid field: [x] found in State.")]
fn refused_policies(#[case] states: serde_json::Value, #[case] reason: &str) {
    let body = json!({"policy": {"description": "d", "default_state": "hot", "states": states}});
    assert_eq!(parse(&body).unwrap_err(), reason);
}

#[test]
fn a_policy_that_is_no_object_has_no_description() {
    for body in [r#"{"policy": "x"}"#, r#"{"policy": []}"#, "{}"] {
        let error = Policy::parse("p", body.as_bytes(), 0).unwrap_err();
        assert_eq!(error.reason, "description is null", "{body}");
    }
}

#[test]
fn conditions_of_null_are_none() {
    let transitions = json!([{"state_name": "hot", "conditions": null}]);
    let states = json!([{"name": "hot", "transitions": transitions}]);
    let body = json!({"policy": {"description": "d", "default_state": "hot", "states": states}});
    let policy = Policy::parse("p", body.to_string().as_bytes(), 0).unwrap();
    assert_eq!(policy.states[0].transitions[0].conditions, None);
}
