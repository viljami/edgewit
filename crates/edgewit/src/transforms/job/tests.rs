use std::collections::HashMap;

use edgewit_transform::state::State;
use serde_json::{Value, json};

use super::to_run;
use crate::transforms::store::{Entry, Stored};

/// The transform `t`, which runs every ten seconds from 0 on.
fn stored(changes: &Value) -> Stored {
    let mut transform = json!({
        "enabled": true,
        "schedule": {"interval": {"period": 10, "unit": "Seconds", "start_time": 0}},
        "description": "", "source_index": "s", "target_index": "t", "page_size": 1,
        "groups": [{"terms": {"source_field": "k"}}],
    });
    for (name, value) in changes.as_object().unwrap() {
        transform[name] = value.clone();
    }
    let mut stored = Stored::default();
    let entry = Entry {
        version: 0,
        seq_no: 0,
        transform,
        state: State::default(),
        user: None,
    };
    stored.put("t", entry);
    stored
}

#[test]
fn a_transform_runs_when_it_is_due_and_not_before() {
    let (mut due, stored) = (HashMap::new(), stored(&json!({})));
    let mut runs = |now| to_run(&mut due, stored.clone(), now).len();
    let found: Vec<usize> = [3000, 9999, 10_000, 10_001, 45_000, 49_000, 50_000]
        .into_iter()
        .map(&mut runs)
        .collect();
    assert_eq!(found, [0, 0, 1, 0, 1, 0, 1]);
}

#[test]
fn a_change_sets_the_time_anew() {
    let mut due = HashMap::new();
    let mut stored = stored(&json!({}));
    assert_eq!(to_run(&mut due, stored.clone(), 3000).len(), 0);
    let mut entry = stored.get("t").unwrap().clone();
    entry.transform["schedule"]["interval"]["period"] = json!(20);
    stored.put("t", entry);
    assert_eq!(to_run(&mut due, stored.clone(), 9000).len(), 0);
    assert_eq!(to_run(&mut due, stored.clone(), 10_000).len(), 0);
    assert_eq!(to_run(&mut due, stored, 20_000).len(), 1);
}

#[test]
fn a_transform_that_is_off_or_cannot_be_read_does_not_run() {
    for changes in [json!({"enabled": false}), json!({"groups": []})] {
        let (mut due, stored) = (HashMap::new(), stored(&changes));
        assert_eq!(to_run(&mut due, stored.clone(), 3000).len(), 0);
        assert_eq!(to_run(&mut due, stored, 90_000).len(), 0);
    }
}

#[test]
fn a_deleted_transform_is_forgotten() {
    let mut due = HashMap::new();
    to_run(&mut due, stored(&json!({})), 3000);
    assert_eq!(due.len(), 1);
    to_run(&mut due, Stored::default(), 4000);
    assert_eq!(due.len(), 0);
}
