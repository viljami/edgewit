//! Tasks that take a while.

use std::cell::Cell;

use rstest::{fixture, rstest};
use serde_json::json;

use super::*;

#[fixture]
fn registry() -> Registry {
    let count = Cell::new(0);
    let new_id = || {
        count.set(count.get() + 1);
        Ok(format!("t{}", count.get()))
    };
    let mut registry = Registry::default();
    for node in ["n", "n", "other"] {
        let at = At {
            now: 1,
            node,
            new_id: &new_id,
        };
        registry
            .begin(REGISTER, "TEXT_EMBEDDING", None, at)
            .unwrap();
    }
    registry
}

#[rstest]
fn a_task_ends_with_its_model_or_its_error(mut registry: Registry) {
    let mut expected = json!({"task_type": "REGISTER_MODEL", "function_name": "TEXT_EMBEDDING", "state": "CREATED",
        "worker_node": ["n"], "create_time": 1, "last_update_time": 1, "is_async": true});
    assert_eq!(registry.task("t1").unwrap().show(), expected);
    registry.end("t1", Some("m"), None, 5);
    expected["model_id"] = json!("m");
    expected["state"] = json!("COMPLETED");
    expected["last_update_time"] = json!(5);
    assert_eq!(registry.task("t1").unwrap().show(), expected);
    registry.end("t2", None, Some("why".to_owned()), 5);
    let failed = registry.task("t2").unwrap().show();
    assert_eq!(
        (&failed["state"], &failed["error"]),
        (&json!("FAILED"), &json!("why"))
    );
    registry.end("gone", None, None, 5);
    assert!(registry.task("gone").is_err());
}

#[rstest]
fn a_node_that_was_restarted_ends_what_it_no_longer_does(mut registry: Registry) {
    registry.end("t1", Some("m"), None, 2);
    registry.end_lost("n", &HashSet::from(["t2".to_owned()]), 9);
    let state = |registry: &Registry, id| registry.task(id).unwrap().state;
    assert_eq!(
        ["t1", "t2", "t3"].map(|id| state(&registry, id)),
        [State::Completed, State::Created, State::Created]
    );
    registry.end_lost("n", &HashSet::new(), 9);
    assert_eq!(
        ["t1", "t2", "t3"].map(|id| state(&registry, id)),
        [State::Completed, State::Failed, State::Created]
    );
    let lost = registry.task("t2").unwrap();
    assert_eq!(
        lost.error.as_deref(),
        Some("the node was restarted before it was done")
    );
    assert_eq!(lost.last_update_time, Some(9));
}
