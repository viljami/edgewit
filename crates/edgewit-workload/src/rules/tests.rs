use rstest::rstest;

use super::*;

/// The groups `a` and `b`, whose ids are their names.
fn groups() -> Groups {
    let mut groups = Groups::default();
    for name in ["a", "b"] {
        let body =
            json!({"name": name, "resiliency_mode": "soft", "resource_limits": {"cpu": 0.1}});
        let asked = crate::asked::Asked::read(&body).expect("a group");
        let made = groups.create(asked, (name.to_owned(), 1), 9);
        assert!(made.is_ok());
    }
    groups
}

fn asked(description: &str, indices: &[&str], group: &str) -> Asked {
    let body =
        json!({"description": description, "index_pattern": indices, "workload_group": group});
    Asked::read(&body).expect("a rule")
}

fn add(rules: &mut Rules, asked: Asked) -> Result<String, IndexError> {
    let made = rules.create(asked, &groups(), ("now".to_owned(), 3));
    made.map(|rule| rule.id.clone())
}

/// The descriptions of the rules in an answer, in order of their names.
fn found(answer: &Value) -> Vec<&str> {
    let rules = answer["rules"].as_array().expect("rules");
    let names = rules.iter().map(|rule| rule["description"].as_str());
    let mut names: Vec<&str> = names.map(Option::unwrap_or_default).collect();
    names.sort_unstable();
    names
}

fn filter(parameters: &[(&str, &str)]) -> Filter {
    let mut filter = Filter::default();
    for (name, text) in parameters {
        assert_eq!(filter.take(name, text), Ok(true));
    }
    filter
}

#[test]
fn only_workload_groups_have_rules() {
    assert_eq!(check_feature("workload_group"), Ok(()));
    let refused = check_feature("nope").expect_err("a refusal");
    let reason = "Couldn't find a feature type with name: nope. Make sure you have registered it.";
    assert_eq!(
        refused,
        IndexError::of(ErrorKind::ResourceNotFoundException, reason)
    );
}

#[test]
fn a_rule_is_added_once() {
    let mut rules = Rules::default();
    assert!(rules.is_empty());
    let id = add(&mut rules, asked("d", &["x", "y"], "a")).expect("a rule");
    assert_eq!(
        add(&mut rules, asked("d", &["x", "y"], "a")),
        Ok(id.clone())
    );
    assert_eq!(rules.iter().count(), 1);
    assert!(!rules.is_empty());

    let refused = add(&mut rules, asked("e", &["y"], "b"));
    let reason = format!("Duplicate rule exists under id {id}");
    assert_eq!(refused, Err(IndexError::illegal_argument(reason)));
    let unknown = add(&mut rules, asked("e", &["z"], "c")).expect_err("a refusal");
    assert!(
        unknown
            .reason
            .contains("c is not a valid workload group id.")
    );
}

#[test]
fn there_are_as_many_rules_as_allowed() {
    let mut rules = Rules::default();
    for index in ["1", "2", "3"] {
        assert!(add(&mut rules, asked("d", &[index], "a")).is_ok());
    }
    let refused = add(&mut rules, asked("d", &["4"], "a"));
    let reason = "This create operation will violate the cardinality limit of 3. Please delete some stale or \
                  redundant rules first";
    let expected = IndexError::of(ErrorKind::RejectedExecutionException, reason);
    assert_eq!(refused, Err(expected));
}

#[test]
fn a_rule_changes_and_goes() {
    let mut rules = Rules::default();
    let first = add(&mut rules, asked("d", &["x"], "a")).expect("a rule");
    let second = add(&mut rules, asked("e", &["y"], "a")).expect("a rule");
    let mut update = |id: &str, body: Value| {
        let asked = Asked::read(&body).expect("a change");
        let changed = rules.update(id, asked, &groups(), "later".to_owned());
        changed.map(Rule::shown)
    };
    let changed = update(&second, json!({"workload_group": "b"})).expect("a rule");
    let expected = json!({
        "id": second, "description": "e", "index_pattern": ["y"], "workload_group": "b", "updated_at": "later",
    });
    assert_eq!(changed, expected);
    let clash = update(&second, json!({"index_pattern": ["x"]}));
    let reason = format!("Duplicate rule exists under id {first}");
    assert_eq!(clash, Err(IndexError::illegal_argument(reason)));
    let unknown = update(&second, json!({"workload_group": "c"}));
    assert!(unknown.is_err());
    let none = update("none", json!({}));
    assert_eq!(none, Err(missing("none")));

    let refused = rules.check_unused("the b", "b").expect_err("a refusal");
    let reason = format!(
        "the b workload group has rules with ids: [{second}] .Please delete them first otherwise system will be an \
         inconsistent state."
    );
    assert_eq!(
        refused,
        IndexError::of(ErrorKind::IllegalStateException, reason)
    );
    assert!(rules.delete(&second));
    assert!(!rules.delete(&second));
    assert_eq!(rules.check_unused("the b", "b"), Ok(()));
}

#[test]
fn an_id_finds_one_rule_whatever_else_is_asked() {
    let mut rules = Rules::default();
    let id = add(&mut rules, asked("d", &["x"], "a")).expect("a rule");
    let mut one = filter(&[("index_pattern", "nope")]);
    one.id = Some(id);
    assert_eq!(rules.page(&one).as_ref().map(found), Ok(vec!["d"]));
    one.id = Some("x".to_owned());
    let reason = "Rule with ID x not found.";
    let expected = IndexError::of(ErrorKind::ResourceNotFoundException, reason);
    assert_eq!(rules.page(&one), Err(expected));
}

#[rstest]
#[case::nothing(&[], &["both", "indices", "users"])]
#[case::one_index(&[("index_pattern", "x")], &["indices"])]
#[case::either_index(&[("index_pattern", "x,z")], &["both", "indices"])]
#[case::a_pattern_is_text(&[("index_pattern", "x*")], &[])]
#[case::a_user(&[("principal.username", "al")], &["both", "users"])]
#[case::a_user_or_a_role(&[("principal.username", "bob"), ("principal.role", "r")], &["users"])]
#[case::a_user_and_an_index(&[("principal.username", "al"), ("index_pattern", "x,z")], &["both"])]
#[case::a_role_is_no_user(&[("principal.role", "al")], &[])]
#[case::no_part(&[("principal", "al")], &[])]
#[case::unknown_part(&[("index_pattern.x", "x")], &[])]
#[case::unknown_part_of_users(&[("principal.x", "al")], &[])]
fn parameters_select_rules(#[case] parameters: &[(&str, &str)], #[case] names: &[&str]) {
    let mut rules = Rules::default();
    for (name, attributes) in [
        ("indices", json!({"index_pattern": ["x", "y"]})),
        (
            "users",
            json!({"principal": {"username": ["al"], "role": ["r"]}}),
        ),
        (
            "both",
            json!({"index_pattern": ["z"], "principal": {"username": ["al"]}}),
        ),
    ] {
        let mut body = attributes;
        body["description"] = json!(name);
        body["workload_group"] = json!("a");
        assert!(add(&mut rules, Asked::read(&body).expect("a rule")).is_ok());
    }
    let page = rules.page(&filter(parameters)).expect("rules");
    assert_eq!(found(&page), names);
}

#[rstest]
#[case::eleven(
    "0,1,2,3,4,5,6,7,8,9,10",
    "The attribute value length for index_pattern exceeds the maximum allowed of 10"
)]
#[case::empty(
    "",
    "Invalid attribute value for: index_pattern : String cannot be empty or over 100 characters."
)]
#[case::long(
    "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
    "Invalid attribute value for: index_pattern : String cannot be empty or over 100 characters."
)]
fn a_value_that_cannot_be_is_refused(#[case] text: &str, #[case] reason: &str) {
    let refused = Filter::default().take("index_pattern", text);
    assert_eq!(refused, Err(IndexError::illegal_argument(reason)));
}

#[test]
fn values_at_the_limits_are_fine() {
    let mut filter = Filter::default();
    assert_eq!(
        filter.take("index_pattern", "0,1,2,3,4,5,6,7,8,9"),
        Ok(true)
    );
    assert_eq!(filter.take("index_pattern", &"a".repeat(100)), Ok(true));
    assert_eq!(filter.take("pretty", ""), Ok(false));
}

#[test]
fn a_full_page_says_where_the_next_starts() {
    let mut rules = Rules::default();
    for index in 0..51 {
        let asked = asked("d", &[&index.to_string()], "a");
        let made = rules.create(asked, &groups(), ("now".to_owned(), 100));
        assert!(made.is_ok());
    }
    let ids: Vec<&str> = rules.iter().map(|rule| rule.id.as_str()).collect();
    let page = rules.page(&Filter::default()).expect("rules");
    assert_eq!(page["rules"].as_array().map(Vec::len), Some(50));
    assert_eq!(page["search_after"], json!([ids[49]]));
    let after = Filter {
        after: Some(ids[49].to_owned()),
        ..Filter::default()
    };
    let last = rules.page(&after).expect("rules");
    assert_eq!(last["rules"][0]["id"], ids[50]);
    assert_eq!(last["rules"].as_array().map(Vec::len), Some(1));
    assert_eq!(last.get("search_after"), None);
}
