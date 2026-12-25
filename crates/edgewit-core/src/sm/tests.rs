use rstest::rstest;
use serde_json::json;

use super::*;

/// 2026-01-01T00:00:00Z.
const NOW: i64 = 1_767_225_600_000;

fn daily() -> Value {
    json!({
        "description": "Daily snapshot policy",
        "creation": {"schedule": {"cron": {"expression": "0 8 * * *", "timezone": "UTC"}}, "time_limit": "1h"},
        "deletion": {
            "schedule": {"cron": {"expression": "0 1 * * *", "timezone": "America/Los_Angeles"}},
            "condition": {"max_age": "7d", "max_count": 21, "min_count": 7},
            "time_limit": "1h",
            "snapshot_pattern": "external-backup-*"
        },
        "snapshot_config": {"date_format": "yyyy-MM-dd-HH:mm", "timezone": "America/Los_Angeles", "indices": "*",
            "repository": "s3-repo", "ignore_unavailable": "true", "include_global_state": "false", "partial": "true",
            "metadata": {"any_key": "any_value"}},
        "notification": {"channel": {"id": "NC3OpoEBzEoHMX183R3f"}, "conditions": {"creation": true}}
    })
}

#[test]
fn a_policy_renders_as_opensearch_shows_it() {
    let policy = Policy::parse("daily-policy", &daily(), NOW).unwrap();
    insta::assert_json_snapshot!(policy.render(), @r#"
    {
      "creation": {
        "schedule": {
          "cron": {
            "expression": "0 8 * * *",
            "timezone": "UTC"
          }
        },
        "time_limit": "1h"
      },
      "deletion": {
        "condition": {
          "max_age": "7d",
          "max_count": 21,
          "min_count": 7
        },
        "schedule": {
          "cron": {
            "expression": "0 1 * * *",
            "timezone": "America/Los_Angeles"
          }
        },
        "snapshot_pattern": "external-backup-*",
        "time_limit": "1h"
      },
      "description": "Daily snapshot policy",
      "enabled": true,
      "enabled_time": 1767225600000,
      "last_updated_time": 1767225600000,
      "name": "daily-policy",
      "notification": {
        "channel": {
          "id": "NC3OpoEBzEoHMX183R3f"
        },
        "conditions": {
          "creation": true
        }
      },
      "schedule": {
        "interval": {
          "period": 1,
          "start_time": 1767225600000,
          "unit": "Minutes"
        }
      },
      "schema_version": 31,
      "snapshot_config": {
        "date_format": "yyyy-MM-dd-HH:mm",
        "ignore_unavailable": "true",
        "include_global_state": "false",
        "indices": "*",
        "metadata": {
          "any_key": "any_value"
        },
        "partial": "true",
        "repository": "s3-repo",
        "timezone": "America/Los_Angeles"
      }
    }
    "#);
}

#[test]
fn a_deletion_without_a_schedule_uses_the_creation_schedule() {
    let mut body = daily();
    body["deletion"].as_object_mut().unwrap().remove("schedule");
    let policy = Policy::parse("p", &body, NOW).unwrap();
    assert_eq!(
        policy.deletion.unwrap().schedule,
        body["creation"]["schedule"]
    );
}

#[test]
fn a_disabled_policy_has_no_enabled_time() {
    let mut body = daily();
    body["enabled"] = json!(false);
    let policy = Policy::parse("p", &body, NOW).unwrap();
    assert!(!policy.enabled);
    assert_eq!(policy.enabled_time, None);
}

#[rstest]
#[case::no_workflow(json!({"snapshot_config": {"repository": "r"}}), "Must provide either creation or deletion configuration.")]
#[case::no_config(json!({"creation": {"schedule": {"cron": {"expression": "0 8 * * *"}}}}), "snapshot_config field must not be null")]
#[case::no_repository(json!({"creation": {"schedule": {"cron": {"expression": "0 8 * * *"}}}, "snapshot_config": {}}), "Must provide the repository in snapshot config.")]
#[case::no_creation_schedule(json!({"creation": {}, "snapshot_config": {"repository": "r"}}), "schedule field must not be null")]
#[case::no_deletion_schedule(json!({"deletion": {"condition": {"max_count": 2}}, "snapshot_config": {"repository": "r"}}), "Schedule not provided for neither deletion policy nor creation policy")]
#[case::no_condition(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}}, "snapshot_config": {"repository": "r"}}), "condition must not be null.")]
#[case::no_limit(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}, "condition": {"min_count": 2}}, "snapshot_config": {"repository": "r"}}), "Please provide max_age or max_count.")]
#[case::zero_min(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}, "condition": {"max_count": 2, "min_count": 0}}, "snapshot_config": {"repository": "r"}}), "min_count should be bigger than 0.")]
#[case::max_not_above_min(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}, "condition": {"max_count": 2, "min_count": 2}}, "snapshot_config": {"repository": "r"}}), "max_count should be bigger than min_count.")]
#[case::bad_age(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}, "condition": {"max_age": "7"}}, "snapshot_config": {"repository": "r"}}), "failed to parse setting [max_age] with value [7] as a time value: unit is missing or unrecognized")]
#[case::a_month_as_age(json!({"deletion": {"schedule": {"cron": {"expression": "0 8 * * *"}}, "condition": {"max_age": "1M"}}, "snapshot_config": {"repository": "r"}}), "failed to parse setting [max_age] with value [1M] as a time value: unit is missing or unrecognized")]
#[case::never_runs(json!({"creation": {"schedule": {"cron": {"expression": "0 0 30 2 *"}}}, "snapshot_config": {"repository": "r"}}), "Next execution time from the creation schedule is null, please provide a valid cron expression.")]
fn a_malformed_policy_is_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Policy::parse("p", &body, NOW).unwrap_err().reason, reason);
}

#[rstest]
#[case::fine("daily-policy", None)]
#[case::upper("Daily", Some("Policy name must be lowercase."))]
#[case::underscore("_daily", Some("Policy name must not start with '_'."))]
#[case::hash("a#b", Some("Policy name must not contain '#'."))]
#[case::space(
    "a b",
    Some(
        "Policy name must not contain whitespace.\nPolicy name must not contain the following characters [ , \", *, \\, <, |, ,, >, /, ?]."
    )
)]
fn a_policy_name_must_prefix_a_snapshot_name(#[case] name: &str, #[case] reason: Option<&str>) {
    assert_eq!(
        validate_name(name).err().map(|err| err.reason).as_deref(),
        reason
    );
}

#[test]
fn a_snapshot_name_has_the_policy_the_date_and_a_random_suffix() {
    let policy = Policy::parse("daily", &daily(), NOW).unwrap();
    assert_eq!(
        snapshot_name(&policy, NOW, "abcd1234"),
        "daily-2026-01-01-00:00-abcd1234"
    );
    let mut body = daily();
    body["snapshot_config"] = json!({"repository": "r", "date_format_timezone": "Europe/Helsinki"});
    let policy = Policy::parse("daily", &body, NOW).unwrap();
    assert_eq!(
        snapshot_name(&policy, NOW, "x"),
        "daily-2026-01-01t02:00:00-x"
    );
}
