use edgewit_ml::Refusal;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Defaults, Policy, disabled};
use crate::kind::Kind;

fn read(policy: &Value) -> Result<Policy, Refusal> {
    let fields = json!({"retention_policy": policy});
    Policy::read(fields.as_object().expect("fields"))
}

fn policy(policy: &Value) -> Policy {
    read(policy).expect("rules")
}

#[rstest]
#[case::of_each_kind(
    json!({"history": {"max_count": 3}, "LONG-TERM": {"max_count": "2", "retention_days": 1}, "sessions": {}}),
    json!({"history": {"max_count": 3}, "long-term": {"retention_days": 1, "max_count": 2}, "sessions": {}})
)]
#[case::without_a_limit(
    json!({"sessions": {"retention_days": null, "zz": [1]}}), json!({"sessions": {"retention_days": null}})
)]
#[case::the_largest(
    json!({"sessions": {"max_count": 2_147_483_647}}), json!({"sessions": {"max_count": 2_147_483_647}})
)]
fn rules_are_kept(#[case] value: Value, #[case] shown: Value) {
    let policy = policy(&value);
    assert!(policy.has_rules());
    assert_eq!(policy.show(), Some(shown));
}

#[test]
fn no_rules() {
    assert_eq!(Policy::read(&serde_json::Map::new()), Ok(Policy::Unset));
    assert_eq!(policy(&json!({})), Policy::Unset);
    assert_eq!(Policy::Unset.show(), None);
    let never = policy(&json!(null));
    assert_eq!(never, Policy::Never);
    assert_eq!(never.show(), Some(Value::Null));
    assert!(!never.has_rules() && never.rule(Kind::Sessions).is_none());
}

#[rstest]
#[case::working_memory(
    json!({"working": {"retention_days": 3}}),
    "Working memory retention cannot be configured directly. Working memory is deleted when its parent session expires. To control message lifetime, configure retention on \"sessions\" instead."
)]
#[case::history_for_days(
    json!({"history": {"retention_days": 3}}), "retention_days is not supported for history memory type"
)]
#[case::another_memory(json!({"zz": {}}), "unknown memory type: zz")]
#[case::none_kept(
    json!({"sessions": {"max_count": 0}}), "max_count must be a positive integer or null"
)]
#[case::too_many(
    json!({"sessions": {"retention_days": 2_147_483_648_i64}}),
    "retention_days must be a positive integer or null"
)]
#[case::no_number(json!({"sessions": {"max_count": "x"}}), "For input string: \"x\"")]
fn rules_that_cannot_be(#[case] value: Value, #[case] reason: &str) {
    let refused = read(&value).expect_err("no rules");
    assert_eq!((refused.status, refused.reason.as_str()), (400, reason));
}

#[rstest]
#[case::nothing(json!({}), json!({"sessions": {"retention_days": 1, "max_count": 2}}))]
#[case::one_limit(
    json!({"sessions": {"max_count": 5}}), json!({"sessions": {"retention_days": 1, "max_count": 5}})
)]
#[case::one_limit_less(
    json!({"sessions": {"max_count": null}}),
    json!({"sessions": {"retention_days": 1, "max_count": null}})
)]
#[case::another_kind(
    json!({"history": {"max_count": 5}}),
    json!({"sessions": {"retention_days": 1, "max_count": 2}, "history": {"max_count": 5}})
)]
#[case::to_none(json!(null), json!(null))]
fn rules_change(#[case] change: Value, #[case] expected: Value) {
    let mut rules = policy(&json!({"sessions": {"retention_days": 1, "max_count": 2}}));
    rules.change(policy(&change));
    assert_eq!(rules.show(), Some(expected));
}

#[test]
fn a_container_that_wanted_no_rules_can_have_some_again() {
    let mut rules = Policy::Never;
    rules.change(Policy::Unset);
    assert_eq!(rules, Policy::Never);
    let new = policy(&json!({"history": {"max_count": 5}}));
    rules.change(new.clone());
    assert_eq!(rules, new);
}

#[test]
fn the_limits_of_a_rule() {
    let rules =
        policy(&json!({"sessions": {"retention_days": 1, "max_count": 2}, "long-term": {}}));
    let limits = |kind| rules.rule(kind).map(|rule| (rule.days(), rule.count()));
    assert_eq!(limits(Kind::Sessions), Some((Some(1), Some(2))));
    assert_eq!(limits(Kind::LongTerm), Some((None, None)));
    assert_eq!(limits(Kind::History), None);
}

#[rstest]
#[case::none([-1, 0, -1, 0], None)]
#[case::all(
    [1, 2, 3, 4],
    Some(json!({
        "sessions": {"retention_days": 1, "max_count": 2}, "long-term": {"max_count": 3},
        "history": {"max_count": 4},
    }))
)]
#[case::one([-1, 2, -1, -1], Some(json!({"sessions": {"max_count": 2}})))]
fn the_rules_of_a_cluster(#[case] limits: [i64; 4], #[case] expected: Option<Value>) {
    let [session_days, sessions, facts, history] = limits;
    let defaults = Defaults {
        session_days,
        sessions,
        facts,
        history,
    };
    assert_eq!(defaults.policy().show(), expected);
}

#[test]
fn a_cluster_where_all_memories_stay_says_how_to_change_that() {
    let refused = disabled("pinned");
    assert_eq!(refused.status, 403);
    assert_eq!(
        refused.reason,
        "Cannot set pinned: the memory retention feature is not enabled. To enable it, please update the cluster setting plugins.ml_commons.memory.retention_enabled"
    );
}
