//! Snapshot actions, which run while others may change metadata.

use std::{cell::RefCell, sync::Arc};

use rstest::rstest;

use super::*;
use crate::{
    catalog::Catalog,
    ism::{Policy, budget::Storage, calls::tests::asks_nothing, force_merge::Merge},
    sm::run::Listed,
};

const NOW: i64 = 1_700_000_000_000;

/// `first` without an action, then `second`, which takes a snapshot and deletes the index.
fn policy(id: &str) -> Policy {
    let snapshot = json!({"snapshot": {"repository": "r", "snapshot": "s"}});
    let policy = json!({"policy": {"description": "d", "default_state": "first", "states": [
        {"name": "first", "actions": [], "transitions": [{"state_name": "second"}]},
        {"name": "second", "actions": [snapshot, {"delete": {}}]},
    ]}});
    Policy::parse(id, policy.to_string().as_bytes(), 0).unwrap()
}

/// A repository that `then` happens to while it starts a snapshot.
struct Repository<'a> {
    started: RefCell<Vec<String>>,
    then: &'a dyn Fn(),
}

impl Snapshots for Repository<'_> {
    fn create(&self, _: &str, name: &str, _: &Value) -> Result<(), String> {
        self.started.borrow_mut().push(name.to_owned());
        (self.then)();
        Ok(())
    }

    fn list(&self, _: &str) -> Result<Vec<Listed>, String> {
        Ok(Vec::new())
    }

    fn delete(&self, _: &str, _: &[String]) -> Result<(), String> {
        Ok(())
    }
}

impl Merges for Repository<'_> {
    fn merge(&self, _: &str, _: u32) -> Merge {
        unreachable!("the policies have no force merge")
    }
}

impl Disks for Repository<'_> {
    fn storage(&self) -> Result<Vec<Storage>, String> {
        unreachable!("the policies have no disk budget")
    }
}

asks_nothing!(Repository<'_>);

/// Runs `logs` under the policy `old` to the start of its snapshot, during which `then` happens: its entry afterwards.
fn snapshotted(then: impl Fn(&Engine, &IndexMeta)) -> Managed {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let meta = IndexMeta::new("logs").unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    for id in ["old", "new"] {
        engine.ism().put(policy(id), None).unwrap();
    }
    engine
        .ism()
        .add(std::slice::from_ref(&meta), "old")
        .unwrap();
    let repository = Repository {
        started: RefCell::default(),
        then: &|| then(&engine, &meta),
    };
    // It takes the policy, finds the transition, and takes the snapshot.
    for run in 0..3 {
        assert!(repository.started.borrow().is_empty());
        assert_eq!(run_all(&engine, NOW + run, &repository), [""; 0]);
    }
    assert_eq!(repository.started.borrow().len(), 1);
    engine.ism().managed(&meta).unwrap().unwrap()
}

#[test]
fn a_started_snapshot_is_remembered() {
    let entry = snapshotted(|_, _| {});
    assert_eq!(
        entry.snapshot_name.as_deref(),
        Some("s-2023.11.14-22:13:20.002")
    );
}

#[rstest]
#[case::to_start_again(|_| Managed::default())]
#[case::with_its_snapshot_still_due(|entry| entry)]
fn a_policy_changed_during_the_snapshot_stays_changed(#[case] of: fn(Managed) -> Managed) {
    let entry = snapshotted(|engine, meta| {
        let ism = engine.ism();
        let old = ism.managed(meta).unwrap().unwrap();
        let new = Managed {
            uuid: meta.uuid.clone(),
            policy_id: "new".to_owned(),
            ..of(old)
        };
        ism.record(&meta.name, &meta.uuid, Some(new)).unwrap();
    });
    assert_eq!(
        (entry.policy_id.as_str(), entry.snapshot_name),
        ("new", None)
    );
}

fn action(index: usize, step: &str, status: &str) -> Managed {
    Managed {
        policy: Some(policy("p")),
        state: Some(Phase {
            name: "second".to_owned(),
            start_time: 0,
        }),
        action: Some(ActionMeta {
            name: "snapshot".to_owned(),
            start_time: Some(0),
            index,
            failed: false,
        }),
        step: Some(Step {
            name: step.to_owned(),
            start_time: 0,
            status: status.to_owned(),
        }),
        ..Managed::default()
    }
}

#[rstest]
#[case::no_policy_yet(Managed::default(), false)]
#[case::entering(Managed { policy: Some(policy("p")), transition_to: Some("second".to_owned()), ..Managed::default() }, true)]
#[case::in_a_state_without(Managed { state: Some(Phase { name: "first".to_owned(), start_time: 0 }), ..action(0, "", "") }, false)]
#[case::started(action(0, snapshot::ATTEMPT, "completed"), true)]
#[case::finished(action(0, "wait_for_snapshot", "completed"), false)]
#[case::next_action(action(1, "attempt_delete", "failed"), false)]
#[case::failed(Managed { failed: true, ..action(0, snapshot::ATTEMPT, "failed") }, false)]
#[case::done(Managed { policy_completed: true, ..action(0, snapshot::ATTEMPT, "completed") }, false)]
fn whether_a_snapshot_is_next(#[case] managed: Managed, #[case] next: bool) {
    assert_eq!(goes_out(&managed), next);
}

pub(super) mod actions;
mod asks;
mod change;
mod rollover;
mod shrink;
