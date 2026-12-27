use rstest::rstest;
use serde_json::{Value, json};

use super::{Near, asked, between, listed};

fn pair(one: &str, other: &str, rule: &str, at: i64) -> Value {
    json!({
        "finding1": one,
        "logType1": "dns",
        "finding2": other,
        "logType2": "network",
        "rules": [rule],
        "timestamp": at,
    })
}

fn answer(pairs: &[Value]) -> Value {
    let hits = pairs.iter().map(|pair| json!({"_source": pair}));
    json!({"hits": {"hits": hits.collect::<Value>()}})
}

/// What belongs together with the finding `a`, which was found at 10 seconds.
fn near(pairs: &[Value], count: usize) -> Value {
    let near = Near {
        finding: "a",
        at: 10_000,
        count,
    };
    near.show(&answer(pairs))["findings"].take()
}

#[test]
fn pairs_are_listed_without_their_time() {
    let mut shown = pair("a", "b", "r", 1);
    let listed = listed(&answer(std::slice::from_ref(&shown)));
    shown
        .as_object_mut()
        .expect("an object")
        .remove("timestamp");
    assert_eq!(listed, json!({"findings": [shown]}));
}

#[test]
fn findings_are_near_through_others_and_the_closest_come_first() {
    let pairs = [
        pair("c", "d", "r3", 13_000),
        pair("b", "c", "r2", 11_999),
        pair("a", "b", "r1", 10_999),
        pair("x", "y", "r1", 10_000),
    ];
    let one = |id: &str, log_type: &str, score: f64, rules: &[&str]| json!({"finding": id, "detector_type": log_type, "score": score, "rules": rules});
    let found = json!([
        one("b", "dns", 0.5, &["r2"]),
        one("b", "network", 1.0, &["r1"]),
        one("c", "dns", 0.1, &["r3"]),
        one("c", "network", 0.5, &["r2"]),
        one("d", "network", 0.1, &["r3"]),
    ]);
    let mut shown = near(&pairs, 10);
    let shown_by_id = shown.as_array_mut().expect("a list");
    let scores: Vec<f64> = shown_by_id
        .iter()
        .filter_map(|one| one["score"].as_f64())
        .collect();
    assert!(scores.is_sorted_by(|one, next| one >= next), "{scores:?}");
    shown_by_id.sort_by_key(|one| (one["finding"].to_string(), one["detector_type"].to_string()));
    assert_eq!(shown, found);
}

#[rstest]
#[case::one(1, &["b"])]
#[case::two(2, &["b", "c"])]
fn only_the_closest_pairs_count(#[case] count: usize, #[case] ids: &[&str]) {
    let pairs = [
        json!({"finding1": "a", "logType1": "dns", "finding2": "c", "logType2": "dns", "rules": ["r"], "timestamp": 15_000}),
        json!({"finding1": "a", "logType1": "dns", "finding2": "b", "logType2": "dns", "rules": ["r"], "timestamp": 8_000}),
    ];
    let shown = near(&pairs, count);
    let shown = shown.as_array().expect("a list").iter();
    let shown: Vec<&str> = shown.filter_map(|one| one["finding"].as_str()).collect();
    assert_eq!(shown, ids);
}

#[test]
fn all_rules_that_say_so_are_named() {
    let link = |rule: &str, at: i64| json!({"finding1": "a", "logType1": "dns", "finding2": "b", "logType2": "dns", "rules": [rule], "timestamp": at});
    let shown = near(&[link("r2", 12_000), link("r1", 10_000)], 10);
    let both =
        json!([{"finding": "b", "detector_type": "dns", "score": 1.0, "rules": ["r1", "r2"]}]);
    assert_eq!(shown, both);
}

#[test]
fn a_finding_without_company_has_none() {
    assert_eq!(near(&[pair("x", "y", "r", 10_000)], 10), json!([]));
}

#[test]
fn searches_ask_for_what_is_shown() {
    let range = json!({"range": {"timestamp": {"gte": 1, "lte": 2}}});
    assert_eq!(between(1, 2)["query"], range);
    let filter = json!([{"term": {"id": "f"}}, {"term": {"queries.tags": "dns"}}]);
    assert_eq!(asked("f", "DNS")["query"]["bool"]["filter"], filter);
}
