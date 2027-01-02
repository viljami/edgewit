use rstest::rstest;
use serde_json::{Value, json};

use tantivy::query::Explanation;

use super::{super::tree, explained, hand_down, of};

fn node(value: f32, description: &str, details: &[Value]) -> Value {
    json!({"value": value, "description": description, "details": details})
}

#[test]
fn a_boost_is_said_and_read() {
    assert_eq!(of("Boost x2.5 of ..."), Some(2.5));
    assert_eq!(of("sum of:"), None);
}

#[test]
fn the_whole_keeps_its_value() {
    let sum = || {
        let mut sum = Explanation::new("sum of:", 6.0);
        sum.add_detail(Explanation::new("*:*", 2.0));
        sum
    };
    let boosted = node(6.0, "sum of:", &[node(6.0, "*:*^6.0", &[])]);
    assert_eq!(tree(&explained(sum(), 3.0)), boosted);
    let plain = node(6.0, "sum of:", &[node(2.0, "*:*", &[])]);
    assert_eq!(tree(&explained(sum(), 1.0)), plain);
}

#[test]
fn each_clause_has_the_boost() {
    let score = "score(freq=1.0), computed as boost * idf * tf from:";
    let idf = node(0.5, "idf", &[]);
    let plain = node(
        1.0,
        "weight(t:a in 0)",
        &[node(1.0, score, std::slice::from_ref(&idf))],
    );
    let own = node(2.0, "boost", &[]);
    let boosted = node(
        2.0,
        "weight(t:b in 0)",
        &[node(2.0, score, &[own, idf.clone()])],
    );

    let found = hand_down(node(3.0, "sum of:", &[plain, boosted]), 4.0);

    let with = |boost: f32| node(boost, score, &[node(boost, "boost", &[]), idf.clone()]);
    let expected = node(
        12.0,
        "sum of:",
        &[
            node(4.0, "weight(t:a in 0)", &[with(4.0)]),
            node(8.0, "weight(t:b in 0)", &[with(8.0)]),
        ],
    );
    assert_eq!(found, expected);
}

#[rstest]
#[case::a_leaf("n:[1 TO 2]")]
#[case::another_formula("min of:")]
fn what_has_no_clauses_is_only_scaled(#[case] description: &str) {
    let detail = node(1.0, "a detail", &[]);
    let found = hand_down(node(1.0, description, std::slice::from_ref(&detail)), 3.0);
    assert_eq!(found, node(3.0, description, &[detail]));
}
