use std::sync::Arc;

use edgewit_workload::DEFAULT_GROUP;
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::workload::tests::keep;

/// Two nodes' views of the same directory.
fn nodes() -> (TempDir, Workload, Workload) {
    let dir = tempfile::tempdir().expect("a directory");
    let load = || Workload::load(dir.path()).expect("groups");
    let (one, other) = (load(), load());
    (dir, one, other)
}

#[test]
fn groups_outlive_the_node() {
    let (dir, node, other) = nodes();
    keep(&node, "a", &json!({}));
    let kept = |workload: &Workload| workload.group("a").map(|group| group.name);
    assert_eq!(kept(&node), Some("a".to_owned()));
    assert_eq!(kept(&other), None);
    other.reload().expect("groups");
    assert_eq!(kept(&other), Some("a".to_owned()));
    std::fs::write(dir.path().join(FILE), "{").expect("write");
    let damaged = Workload::load(dir.path()).expect_err("no groups");
    assert!(
        damaged
            .to_string()
            .starts_with("workload.json is damaged: ")
    );
    assert!(other.reload().is_err());
    assert_eq!(kept(&other), Some("a".to_owned()));
}

#[test]
fn a_change_that_fails_changes_nothing() {
    let (_dir, node, _) = nodes();
    keep(&node, "a", &json!({}));
    let failed = node.change(|kept| {
        kept.groups.delete("a")?;
        kept.groups.delete("a")
    });
    assert!(failed.is_err());
    assert!(node.group("a").is_some());
}

#[test]
fn searches_of_no_group_count_together() {
    let workload = Workload::default();
    keep(&workload, "a", &json!({}));
    for id in ["a", "nothing", DEFAULT_GROUP] {
        workload.tally(id).completed();
    }
    let counts = workload.counts().into_iter();
    let counts: Vec<_> = counts
        .map(|(id, counts)| (id, counts.total_completions))
        .collect();
    assert_eq!(counts, [(DEFAULT_GROUP.to_owned(), 2), ("a".to_owned(), 1)]);
}

#[test]
fn the_counts_of_a_group_go_with_it() {
    let workload = Workload::default();
    keep(&workload, "a", &json!({}));
    workload.tally("a").completed();
    workload.tally("").completed();
    workload
        .change(|kept| kept.groups.delete("a"))
        .expect("deleted");
    keep(&workload, "a", &json!({}));
    let counts = workload.counts();
    assert_eq!(counts["a"], Counts::default());
    assert_eq!(counts[DEFAULT_GROUP].total_completions, 1);
    assert!(!Arc::ptr_eq(&workload.tally("a"), &workload.tally("")));
}
