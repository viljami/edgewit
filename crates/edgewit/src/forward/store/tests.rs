use std::collections::BTreeMap;

use serde_json::json;

use super::{Failure, OnError, Progress, Rule, State, render};

fn rule(indices: BTreeMap<String, Progress>) -> Rule {
    Rule {
        index: "logs-*".to_owned(),
        target: "central".to_owned(),
        target_index: "site7-{index}".to_owned(),
        batch_size: 1000,
        on_error: OnError::Stop,
        paused: false,
        user: None,
        generation: 1,
        indices,
    }
}

#[test]
fn a_rule_shows_the_worst_state_and_the_summed_lag_of_its_indices() {
    let caught_up = Progress {
        cursor: Some("7,5".to_owned()),
        visible: 12,
        sent: 12,
        ..Progress::default()
    };
    let stopped = Progress {
        cursor: Some("3~9".to_owned()),
        visible: 10,
        error: Some(Failure {
            state: State::Stopped,
            kind: "mapper_parsing_exception".to_owned(),
            reason: "failed to parse".to_owned(),
            id: Some("a".to_owned()),
        }),
        ..Progress::default()
    };
    let indices = [("logs-1", caught_up), ("logs-2", stopped)];
    let mut rule = rule(
        indices
            .into_iter()
            .map(|(name, progress)| (name.to_owned(), progress))
            .collect(),
    );
    assert_eq!(
        render("up", &rule),
        json!({
            "name": "up", "index": "logs-*", "target": "central", "target_index": "site7-{index}",
            "batch_size": 1000, "on_error": "stop", "status": "stopped", "lag": 7,
            "indices": [
                {"index": "logs-1", "target_index": "site7-logs-1", "status": "running", "lag": 0, "sent": 12,
                 "skipped": 0},
                {"index": "logs-2", "target_index": "site7-logs-2", "status": "stopped", "lag": 7, "sent": 0,
                 "skipped": 0,
                 "error": {"type": "mapper_parsing_exception", "reason": "failed to parse", "_id": "a"}},
            ],
        })
    );
    rule.paused = true;
    assert_eq!(render("up", &rule)["status"], "paused");
}
