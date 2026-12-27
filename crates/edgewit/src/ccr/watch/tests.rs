use serde_json::json;

use super::{Stat, Stats, due, key};
use crate::ccr::rules::Rule;
use crate::ccr::settings::Own;

fn rule(name: &str) -> Rule {
    Rule {
        leader_alias: "edge-1".to_owned(),
        name: name.to_owned(),
        pattern: "logs-*".to_owned(),
        follower_index_pattern: Some("copy-{{leader_index}}".to_owned()),
        user: None,
        settings: Own::new(),
    }
}

fn names(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

#[test]
fn only_leaders_without_a_follower_that_have_not_failed_are_due() {
    let stat = Stat {
        failed_indices: ["logs-3".to_owned()].into(),
        ..Stat::default()
    };
    let due = due(
        &rule("logs"),
        &names(&["logs-1", "logs-2", "logs-3"]),
        |name| name == "copy-logs-1",
        &stat,
    );
    assert_eq!(due, names(&["logs-2"]));
}

#[test]
fn stats_sum_every_rule_then_list_each() {
    let stats = Stats::default();
    let (first, second) = (rule("a"), rule("b"));
    stats.with(|all| {
        all.insert(
            key(&first),
            Stat {
                success: 2,
                failed: 1,
                failed_indices: ["logs-9".to_owned()].into(),
                failed_leader_calls: 3,
                last_execution_time: 7,
                ..Stat::default()
            },
        );
    });
    let body = stats.render(&[first, second]);
    assert_eq!(body["num_success_start_replication"], 2);
    assert_eq!(body["num_failed_start_replication"], 1);
    assert_eq!(body["num_failed_leader_calls"], 3);
    assert_eq!(body["failed_indices"], json!(["logs-9"]));
    assert_eq!(
        body["autofollow_stats"],
        json!([
            {"name": "a", "pattern": "logs-*", "leader_alias": "edge-1", "num_success_start_replication": 2,
             "num_failed_start_replication": 1, "num_failed_leader_calls": 3, "failed_indices": ["logs-9"],
             "last_execution_time": 7},
            {"name": "b", "pattern": "logs-*", "leader_alias": "edge-1", "num_success_start_replication": 0,
             "num_failed_start_replication": 0, "num_failed_leader_calls": 0, "failed_indices": [],
             "last_execution_time": 0},
        ])
    );
}
