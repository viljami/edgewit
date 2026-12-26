use rstest::rstest;
use serde_json::{Value, json};

use super::{User, may_use, own, owns, usable};

fn user(name: &str, roles: &[&str], mapped: &str) -> User {
    User {
        name: name.to_owned(),
        backend_roles: roles.iter().map(|role| (*role).to_owned()).collect(),
        roles: vec![mapped.to_owned()],
    }
}

fn eve() -> User {
    user("eve", &["sales"], "reader")
}

fn admin() -> User {
    user("root", &[], "all_access")
}

/// A container of Bob, who is in sales.
fn container(roles: &Value) -> Value {
    json!({"owner": {"name": "bob", "backend_roles": ["sales"]}, "backend_roles": roles})
}

#[rstest]
#[case::the_owner(user("bob", &[], "reader"), json!(["hr"]), true)]
#[case::an_administrator(admin(), json!(["hr"]), true)]
#[case::with_a_role_of_the_container(eve(), json!(["hr", "sales"]), true)]
#[case::with_a_role_of_the_owner(eve(), json!(null), true)]
#[case::with_a_role_of_the_owner_and_an_empty_list(eve(), json!([]), true)]
#[case::the_roles_of_the_container_count_first(eve(), json!(["hr"]), false)]
#[case::a_stranger(user("mia", &["it"], "reader"), json!(null), false)]
fn who_may_use_a_container(#[case] user: User, #[case] roles: Value, #[case] expected: bool) {
    assert_eq!(may_use(Some(&user), &container(&roles)), expected);
}

#[test]
fn everybody_may_with_security_off() {
    assert!(may_use(None, &container(&json!(["hr"]))));
    assert!(owns(None, &json!("bob")));
    assert_eq!((own(None), usable(None)), (None, None));
}

#[test]
fn a_container_without_an_owner_is_the_administrators() {
    let container = json!({"name": "made while security was off"});
    assert!(!may_use(Some(&eve()), &container));
    assert!(may_use(Some(&admin()), &container));
}

#[rstest]
#[case::their_own(json!("eve"), true)]
#[case::of_somebody_else(json!("bob"), false)]
#[case::of_nobody(json!(null), false)]
fn a_memory_is_its_owners(#[case] owner: Value, #[case] expected: bool) {
    assert_eq!(owns(Some(&eve()), &owner), expected);
    assert!(owns(Some(&admin()), &owner));
}

#[test]
fn a_search_finds_what_a_user_may_see() {
    assert_eq!(
        own(Some(&eve())),
        Some(json!({"term": {"owner_id": "eve"}}))
    );
    let expected = json!({"bool": {"should": [
        {"terms": {"backend_roles.keyword": ["sales"]}},
        {"nested": {"path": "owner", "query": {"term": {"owner.name.keyword": "eve"}}}},
        {"bool": {
            "filter": [{"nested": {
                "path": "owner", "query": {"terms": {"owner.backend_roles.keyword": ["sales"]}},
            }}],
            "must_not": [{"exists": {"field": "backend_roles"}}],
        }},
    ]}});
    assert_eq!(usable(Some(&eve())), Some(expected));
    assert_eq!((own(Some(&admin())), usable(Some(&admin()))), (None, None));
}
