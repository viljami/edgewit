use rstest::rstest;
use serde_json::{Value, json};

use super::{ago, conversations, old_words, orphans, pinned, spared, steps, strays, time, words};
use crate::{
    kind::Kind,
    retention::{Policy, Rule},
};

/// A day in November 2023.
const NOW: i64 = 1_700_000_000_000;
const DAY: i64 = 86_400_000;

fn rule(kind: Kind, limits: &Value) -> Rule {
    let fields = json!({"retention_policy": {kind.name(): limits}});
    let policy = Policy::read(fields.as_object().expect("fields")).expect("rules");
    policy.rule(kind).expect("a rule").clone()
}

fn before(field: &str, cutoff: i64, seconds: i64) -> Value {
    json!({"bool": {"minimum_should_match": 1, "should": [
        {"range": {field: {"gte": 10_000_000_000_i64, "lt": cutoff}}},
        {"range": {field: {"lt": seconds}}},
    ]}})
}

fn of_container() -> Value {
    json!({"term": {"memory_container_id": "c"}})
}

fn is_pinned() -> Value {
    json!({"term": {"pinned": true}})
}

#[rstest]
#[case::a_number(json!(NOW), Some(NOW))]
#[case::seconds(json!(1_700_000_000), Some(NOW))]
#[case::text(json!("1700000000000"), Some(NOW))]
#[case::the_first_in_milliseconds(json!(10_000_000_000_i64), Some(10_000_000_000))]
#[case::the_last_in_seconds(json!(9_999_999_999_i64), Some(9_999_999_999_000))]
#[case::zero(json!(0), Some(0))]
#[case::no_time(json!("x"), None)]
#[case::nothing(json!(null), None)]
fn a_time(#[case] value: Value, #[case] expected: Option<i64>) {
    assert_eq!(time(&value), expected);
}

#[test]
fn days_ago() {
    assert_eq!(ago(NOW, 2), NOW - 2 * DAY);
}

#[test]
fn first_the_old_ones_then_the_oldest_of_too_many() {
    let limits = json!({"retention_days": 1, "max_count": 5});
    let steps = steps(Kind::Sessions, &rule(Kind::Sessions, &limits), "c", NOW);
    let old = before("last_updated_time", NOW - DAY, 1_699_913_600);
    let [days, count] = steps.as_slice() else {
        panic!("{steps:?}")
    };
    assert_eq!((days.reason, days.keep), ("retention_days", 0));
    assert_eq!(
        days.query,
        json!({"bool": {"filter": [of_container(), old], "must_not": [is_pinned()]}})
    );
    assert_eq!((count.reason, count.keep), ("max_count", 5));
    assert_eq!(
        count.query,
        json!({"bool": {"filter": [of_container()], "must_not": [is_pinned(), old]}})
    );
}

#[rstest]
#[case::facts_by_their_last_change(Kind::LongTerm, "last_updated_time")]
#[case::history_by_its_beginning(Kind::History, "created_time")]
fn the_oldest_come_first(#[case] kind: Kind, #[case] clock: &str) {
    let steps = steps(kind, &rule(kind, &json!({"max_count": 5})), "c", NOW);
    let query = json!({"bool": {"filter": [of_container()], "must_not": [is_pinned()]}});
    assert_eq!(steps.len(), 1);
    let mut search = json!({
        "query": query, "size": 10, "track_total_hits": true, "_source": false,
        "sort": [{clock: "asc"}, {"_id": "asc"}],
    });
    assert_eq!(steps[0].oldest(10, None), search);
    search["search_after"] = json!([1, "a"]);
    assert_eq!(steps[0].oldest(10, Some(&json!([1, "a"]))), search);
    assert_eq!(
        steps[0].only(&["a".to_owned()]),
        json!({"bool": {"filter": [query, {"ids": {"values": ["a"]}}]}})
    );
}

#[test]
fn a_rule_without_limits_is_about_nothing() {
    let rule = rule(Kind::Sessions, &json!({"max_count": null}));
    assert_eq!(steps(Kind::Sessions, &rule, "c", NOW), []);
    assert_eq!(spared(Kind::Sessions, &rule, "c", NOW), None);
}

#[test]
fn pinned_memories() {
    let query = json!({"bool": {"filter": [of_container(), is_pinned()], "must_not": []}});
    assert_eq!(pinned("c"), query);
    let rule = rule(Kind::Sessions, &json!({"retention_days": 1}));
    let old = before("last_updated_time", NOW - DAY, 1_699_913_600);
    assert_eq!(
        spared(Kind::Sessions, &rule, "c", NOW),
        Some(json!({"bool": {"filter": [of_container(), is_pinned(), old], "must_not": []}}))
    );
}

#[test]
fn what_was_said() {
    let ids = ["a".to_owned(), "b".to_owned()];
    let said = json!({"bool": {"minimum_should_match": 1, "should": [
        {"terms": {"session_id": ids}}, {"terms": {"namespace.session_id": ids}},
    ]}});
    let within = |filter: Value| json!({"bool": {"filter": filter, "must_not": []}});
    let old = before("created_time", NOW, 1_700_000_000);
    assert_eq!(words("c", &ids), within(json!([of_container(), said])));
    assert_eq!(old_words("c", NOW), within(json!([of_container(), old])));
    assert_eq!(
        orphans("c", &ids, NOW),
        within(json!([of_container(), said, old]))
    );
}

#[test]
fn what_nobody_said_in_no_conversation() {
    let named = |field: &str| json!({"exists": {"field": field}});
    let old = before("created_time", NOW, 1_700_000_000);
    assert_eq!(
        strays("c", NOW),
        json!({"bool": {"filter": [of_container(), old], "must_not": [
            named("session_id"), named("namespace.session_id"), named("namespace.user_id"),
            named("namespace.agent_id"),
        ]}})
    );
}

#[test]
fn the_conversations_with_old_words() {
    let mut search = json!({
        "size": 0, "query": old_words("c", NOW),
        "aggs": {"sessions": {"composite": {
            "size": 1000, "sources": [{"session_id": {"terms": {"field": "session_id"}}}],
        }}},
    });
    assert_eq!(conversations("c", NOW, None), search);
    let after = json!({"session_id": "a"});
    search["aggs"]["sessions"]["composite"]["after"] = after.clone();
    assert_eq!(conversations("c", NOW, Some(&after)), search);
}

#[test]
fn a_cutoff_far_in_the_future_never_takes_seconds_for_milliseconds() {
    let far = 20_000_000_000_000;
    let old = before("created_time", far, 10_000_000_000);
    assert_eq!(old_words("c", far)["bool"]["filter"][1], old);
}
