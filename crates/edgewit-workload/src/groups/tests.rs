use serde_json::{Value, json};

use super::*;

fn asked(body: &Value) -> Asked {
    Asked::read(body).expect("a body")
}

fn of_cpu(name: &str, share: f64) -> Asked {
    asked(&json!({"name": name, "resiliency_mode": "soft", "resource_limits": {"cpu": share}}))
}

/// The groups `b`, with the id `1`, and `a`, with the id `2`.
fn groups() -> Groups {
    let mut groups = Groups::default();
    assert!(groups.is_empty());
    for (name, id) in [("b", "1"), ("a", "2")] {
        let made = groups.create(of_cpu(name, 0.4), (id.to_owned(), 1), 2);
        assert_eq!(made.map(|group| group.name.clone()), Ok(name.to_owned()));
    }
    groups
}

fn reason<T>(result: Result<T, IndexError>) -> String {
    result.err().expect("a refusal").reason
}

#[test]
fn groups_are_found_by_name_and_id() {
    let groups = groups();
    assert!(!groups.is_empty());
    let names: Vec<&str> = groups.iter().map(|group| group.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(groups.get("1").map(|group| group.name.as_str()), Some("b"));
    assert_eq!(groups.get("a"), None);
    assert_eq!(groups.named("a").map(|group| group.id.as_str()), Ok("2"));
    let missing = "No WorkloadGroup exists with the provided name: c";
    assert_eq!(reason(groups.named("c")), missing);
    let long = "WorkloadGroup.name shouldn't be null, empty or more than 50 chars long";
    assert_eq!(reason(groups.named(&"c".repeat(51))), long);
}

/// OpenSearch 3.10.1's words.
#[test]
fn a_group_that_does_not_fit_is_not_made() {
    let mut all = groups();
    let id = || ("3".to_owned(), 1);
    assert_eq!(
        reason(all.create(of_cpu("c", 0.1), id(), 2)),
        "Can't create more than 2 WorkloadGroups in the system."
    );
    assert_eq!(
        reason(all.create(of_cpu("a", 0.1), id(), 3)),
        "WorkloadGroup with name a already exists. Not creating a new one."
    );
    assert_eq!(
        reason(all.create(of_cpu("c", 0.4), id(), 3)),
        "Total resource allocation for cpu will go above the max limit of 1.0."
    );
    assert_eq!(all, groups());
}

#[test]
fn a_changed_group_shares_with_the_others() {
    let mut groups = groups();
    let limit = |share: f64| asked(&json!({"resource_limits": {"cpu": share}}));
    let changed = groups.update("a", limit(0.6), 7).expect("a group");
    assert_eq!(
        (changed.limits.values().sum::<f64>(), changed.updated_at),
        (0.6, 7)
    );
    let changed = groups.update("a", limit(0.5), 8);
    assert!(changed.is_ok(), "its own old limit does not count");
    assert_eq!(
        reason(groups.update("a", limit(0.7), 8)),
        "Total resource allocation for cpu will go above the max limit of 1.0."
    );
    assert_eq!(
        reason(groups.update("c", Asked::default(), 8)),
        "No WorkloadGroup exists with the provided name: c"
    );
    assert_eq!(groups.named("b").map(|group| group.updated_at), Ok(1));
}

#[test]
fn a_removed_group_is_gone() {
    let mut groups = groups();
    assert_eq!(groups.delete("a").map(|group| group.id), Ok("2".to_owned()));
    assert_eq!(
        reason(groups.delete("a")),
        "No WorkloadGroup exists with the provided name: a"
    );
    assert_eq!(groups.iter().count(), 1);
}
