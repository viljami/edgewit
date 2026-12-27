use rstest::rstest;
use serde_json::{Value, json};

use super::{Found, Pair, Rule, Side, candidates, pairs};

/// The finding `id` about the document with the same id, in the index of its type.
fn found(id: &str, log_type: &str, at: i64) -> Found {
    let body = json!({
        "id": id,
        "index": log_type,
        "related_doc_ids": [id],
        "queries": [{"tags": ["high", log_type, "attack.t1078"]}],
        "timestamp": at,
    });
    Found::read(&body).expect("a finding")
}

fn rule(queries: &Value) -> Rule {
    let body = json!({"name": "a rule", "correlate": queries, "time_window": 1000});
    Rule::parse(&body).expect("a rule")
}

/// What a search answers that found these documents of the index, with these values of the field `f`.
fn answer(index: &str, documents: &[(&str, Value)]) -> Value {
    let hits = documents
        .iter()
        .map(|(id, values)| json!({"_index": index, "_id": id, "fields": {"f": values}}));
    json!({"hits": {"hits": hits.collect::<Value>()}})
}

/// The ids of the pairs.
fn ids(pairs: &[Pair]) -> Vec<String> {
    pairs.iter().map(Pair::id).collect()
}

/// A rule that joins `dns` and `net` by the field `f`.
fn by_field() -> Rule {
    rule(&json!([
        {"index": "dns", "category": "dns", "field": "f"},
        {"index": "net", "category": "network", "field": "f"},
    ]))
}

#[test]
fn findings_with_the_same_value_belong_together() {
    let rule = by_field();
    let candidates = [
        found("d1", "dns", 500),
        found("n1", "network", 400),
        found("n2", "network", 400),
        found("n3", "network", 400),
        found("o1", "linux", 400),
    ];
    let sides = [
        Side::read(&rule.queries[0], &answer("dns", &[("d1", json!(["a", 7]))])),
        Side::read(
            &rule.queries[1],
            &answer(
                "network",
                &[("n1", json!([7])), ("n2", json!(["b"])), ("o1", json!([7]))],
            ),
        ),
    ];
    let made = pairs(("r", &rule), &candidates, |id| id == "d1", &sides);
    let [pair] = &made[..] else {
        panic!("{made:?}");
    };
    let shown = json!({
        "finding1": "d1",
        "logType1": "dns",
        "finding2": "n1",
        "logType2": "network",
        "rules": ["r"],
        "timestamp": 500,
    });
    assert_eq!((pair.render(), pair.id()), (shown, "d1:n1".to_owned()));
    let nothing_new = pairs(("r", &rule), &candidates, |id| id == "n2", &sides);
    assert_eq!(nothing_new, []);
}

/// So that two detectors that find them at once keep one pair.
#[rstest]
#[case::the_later(500, 400, "d1:n1")]
#[case::the_one_before(400, 500, "n1:d1")]
#[case::at_the_same_time(500, 500, "n1:d1")]
fn a_pair_is_the_same_from_both_sides(#[case] dns: i64, #[case] net: i64, #[case] id: &str) {
    let rule = rule(&json!([
        {"index": "dns", "category": "dns", "query": "x"},
        {"index": "net", "category": "network", "query": "x"},
    ]));
    let candidates = [found("d1", "dns", dns), found("n1", "network", net)];
    let sides = [
        Side::read(&rule.queries[0], &answer("dns", &[("d1", Value::Null)])),
        Side::read(&rule.queries[1], &answer("network", &[("n1", Value::Null)])),
    ];
    for new in ["d1", "n1"] {
        let made = pairs(("r", &rule), &candidates, |id| id == new, &sides);
        assert_eq!(ids(&made), [id]);
    }
}

#[rstest]
#[case::as_far_as_the_window(1000, 1)]
#[case::further(1001, 0)]
fn a_window_ends(#[case] apart: i64, #[case] count: usize) {
    let rule = by_field();
    let sides = [Side::read(
        &rule.queries[0],
        &answer("dns", &[("a", json!([1])), ("b", json!([1]))]),
    )];
    for (first, second) in [(0, apart), (apart, 0)] {
        let candidates = [found("a", "dns", first), found("b", "dns", second)];
        let made = pairs(("r", &rule), &candidates, |id| id == "a", &sides);
        assert_eq!(made.len(), count);
    }
}

#[test]
fn a_finding_keeps_those_that_are_closest_in_time() {
    let rule = by_field();
    let names: Vec<String> = (0..=101).map(|at| format!("f{at:03}")).collect();
    let documents: Vec<(&str, Value)> = names.iter().map(|id| (id.as_str(), json!([1]))).collect();
    let sides = [Side::read(&rule.queries[0], &answer("dns", &documents))];
    let candidates: Vec<Found> = names
        .iter()
        .zip(0..)
        .map(|(id, at)| found(id, "dns", at))
        .collect();
    let made = pairs(("r", &rule), &candidates, |id| id == "f101", &sides);
    assert_eq!(made.len(), 100);
    assert_eq!(made[0].id(), "f101:f100");
    assert!(!ids(&made).contains(&"f101:f000".to_owned()));
}

#[test]
fn a_rule_asks_for_findings_around_the_new_ones() {
    let rule = by_field();
    let new = [
        found("d2", "dns", 9000),
        found("n1", "network", 5000),
        found("o1", "linux", 1),
    ];
    let search = candidates(&rule, &new).expect("a search");
    let filter = json!([
        {"terms": {"queries.tags": ["dns", "network"]}},
        {"range": {"timestamp": {"gte": 4000, "lte": 10000}}},
    ]);
    assert_eq!(search["query"]["bool"]["filter"], filter);
    assert_eq!(search["sort"], json!([{"timestamp": "desc"}]));
    assert_eq!(candidates(&rule, &new[2..]), None);
}
