use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{asked, groups::Groups, rule::Asked};

/// The rules for the groups `A` and `B`: what each looks at.
fn rules(made: &[(&str, Value)]) -> Rules {
    let mut groups = Groups::default();
    for name in ["A", "B"] {
        let body =
            json!({"name": name, "resiliency_mode": "soft", "resource_limits": {"cpu": 0.1}});
        let asked = asked::Asked::read(&body).expect("a group");
        assert!(groups.create(asked, (name.to_owned(), 1), 9).is_ok());
    }
    let mut rules = Rules::default();
    for (number, (group, attributes)) in (0..).zip(made) {
        let mut body = attributes.clone();
        body["description"] = json!(number);
        body["workload_group"] = json!(group);
        let asked = Asked::read(&body).expect("a rule");
        assert!(rules.create(asked, &groups, (String::new(), 9)).is_ok());
    }
    rules
}

fn texts(texts: &[&str]) -> Vec<String> {
    texts.iter().map(|text| (*text).to_owned()).collect()
}

/// As recorded from OpenSearch 3.10.1 with its workload management plugin and without its security plugin.
#[rstest]
#[case::longer_pattern(&["logs-web"], Some("B"))]
#[case::only_pattern(&["logs-app"], Some("A"))]
#[case::pattern_in_a_pattern(&["logs-*"], Some("A"))]
#[case::all(&["*"], None)]
#[case::tie(&["logs-web", "logs-app"], None)]
#[case::tie_of_names(&["b", "other"], None)]
#[case::sum(&["other", "logs-web"], Some("B"))]
#[case::nothing_named(&[], None)]
#[case::no_rule(&["zz"], None)]
fn the_indices_find_a_group(#[case] indices: &[&str], #[case] group: Option<&str>) {
    let rules = rules(&[
        ("A", json!({"index_pattern": ["logs*", "b"]})),
        ("B", json!({"index_pattern": ["logs-web*", "other"]})),
    ]);
    let search = Search {
        principals: None,
        indices: texts(indices),
    };
    assert_eq!(rules.group_of(&search), group);
}

/// As OpenSearch's source decides it: the user first, then the indices.
#[rstest]
#[case::the_name(
    json!({"principal": {"username": ["al"]}}), json!({"principal": {"role": ["r", "s"]}}), Some("A")
)]
#[case::more_roles(
    json!({"principal": {"role": ["r"]}}), json!({"principal": {"role": ["s", "t"]}}), Some("B")
)]
#[case::start_of_a_name(
    json!({"principal": {"username": ["a*"]}}), json!({"principal": {"role": ["r"]}}), Some("A")
)]
#[case::the_user_before_the_index(
    json!({"principal": {"role": ["r"]}}), json!({"index_pattern": ["logs"]}), Some("A")
)]
#[case::the_index_breaks_a_tie(
    json!({"principal": {"role": ["r"]}, "index_pattern": ["lo*"]}),
    json!({"principal": {"role": ["s"]}, "index_pattern": ["log*"]}),
    Some("B")
)]
#[case::both_must_fit(
    json!({"principal": {"username": ["al"]}, "index_pattern": ["x"]}), json!({"index_pattern": ["l*"]}), Some("B")
)]
#[case::another_user(
    json!({"principal": {"username": ["bob"]}}), json!({"principal": {"username": ["r"]}}), None
)]
fn the_user_finds_a_group(#[case] a: Value, #[case] b: Value, #[case] group: Option<&str>) {
    let rules = rules(&[("A", a), ("B", b)]);
    let search = Search {
        principals: Some(texts(&["username|al", "role|r", "role|s", "role|t"])),
        indices: texts(&["logs"]),
    };
    assert_eq!(rules.group_of(&search), group);
}

#[test]
fn a_pattern_counts_once_for_a_group() {
    let users = |name: &str| json!({"principal": {"username": [name]}, "index_pattern": ["lo*"]});
    let rules = rules(&[
        ("A", users("al")),
        ("A", users("a*")),
        (
            "B",
            json!({"principal": {"username": ["al*"]}, "index_pattern": ["logs"]}),
        ),
    ]);
    let search = |principal: &str| Search {
        principals: Some(texts(&[principal])),
        indices: texts(&["logs"]),
    };
    // Two rules of A have `lo*`, which is half of `logs`: both would be as good as `logs` itself.
    assert_eq!(rules.group_of(&search("username|alx")), Some("B"));
    assert_eq!(rules.group_of(&search("username|al")), Some("A"));
}

#[test]
fn a_rule_for_users_fits_nobody_without_users() {
    let users = json!({"principal": {"username": ["*"]}, "index_pattern": ["logs"]});
    let rules = rules(&[("A", users)]);
    let mut search = Search {
        principals: None,
        indices: texts(&["logs"]),
    };
    assert_eq!(rules.group_of(&search), None);
    search.principals = Some(texts(&["username|al"]));
    assert_eq!(rules.group_of(&search), Some("A"));
    assert_eq!(Rules::default().group_of(&search), None);
}

#[rstest]
#[case::same("logs", "logs", Some(1.0))]
#[case::start("lo*", "logs", Some(0.5))]
#[case::any("*", "logs", Some(0.0))]
#[case::same_pattern("lo*", "lo*", Some(2.0 / 3.0))]
#[case::longer("logs", "lo", None)]
#[case::shorter("lo", "logs", None)]
fn a_pattern_fits_as_far_as_it_reaches(
    #[case] pattern: &str,
    #[case] value: &str,
    #[case] score: Option<f64>,
) {
    let near = |(fit, score): (f64, f64)| (fit - score).abs() < SAME;
    let found = fit(pattern, value);
    assert_eq!(found.is_some(), score.is_some());
    assert!(found.zip(score).is_none_or(near));
}
