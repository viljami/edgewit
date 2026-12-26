//! When an index leaves a state: each condition at its limit, and one step past it.

use std::{cell::OnceCell, path::Path, sync::Arc};

use rstest::rstest;

use super::*;
use crate::{
    catalog::Catalog,
    engine::Engine,
    ism::{
        budget::{Disks, Storage},
        calls::tests::asks_nothing,
        force_merge::{Merge, Merges},
        managed::Phase,
    },
    shard::Change,
    sm::run::{Listed, Snapshots},
};

const NOW: i64 = 1_700_000_000_000;

/// No condition here asks a node for anything.
struct Nothing;

impl Snapshots for Nothing {
    fn create(&self, _: &str, _: &str, _: &Value) -> Result<(), String> {
        unreachable!("no snapshot action")
    }

    fn list(&self, _: &str) -> Result<Vec<Listed>, String> {
        unreachable!("no snapshot action")
    }

    fn delete(&self, _: &str, _: &[String]) -> Result<(), String> {
        unreachable!("no snapshot action")
    }
}

impl Merges for Nothing {
    fn merge(&self, _: &str, _: u32) -> Merge {
        unreachable!("no force merge action")
    }
}

impl Disks for Nothing {
    fn storage(&self) -> Result<Vec<Storage>, String> {
        unreachable!("no disk budget")
    }
}

asks_nothing!(Nothing);

/// `logs`, created 1,000 ms before `NOW`, with three documents.
fn engine(dir: &Path) -> (Engine, IndexMeta) {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.creation_date = u64::try_from(NOW - 1000).unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    engine.recover().unwrap();
    for id in ["1", "2", "3"] {
        let (_, shard) = engine.index_for("logs", id).unwrap();
        shard
            .write(id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
    }
    engine.refresh("logs").unwrap();
    (engine, meta)
}

/// The entry of `logs`, rolled over 500 ms before `NOW`, after a check of a state that `conditions` end.
fn checked(engine: &Engine, meta: &IndexMeta, conditions: &Value) -> Managed {
    let policy = json!({"policy": {"description": "d", "default_state": "first", "states": [
        {"name": "first", "actions": [], "transitions": [
            {"state_name": "second", "conditions": conditions}
        ]},
        {"name": "second", "actions": []},
    ]}});
    let policy = Policy::parse("p", policy.to_string().as_bytes(), 0).unwrap();
    let mut managed = Managed {
        state: Some(Phase {
            name: "first".to_owned(),
            start_time: 0,
        }),
        rollover_time: Some(NOW - 500),
        ..Managed::default()
    };
    let api = &Nothing;
    let usage = OnceCell::new();
    let run_of = Run {
        engine,
        now_ms: NOW,
        api,
        usage,
    };
    run(&run_of, meta, &policy, &mut managed).unwrap();
    managed
}

fn status(managed: &Managed) -> (&str, Option<&str>) {
    let step = managed.step.as_ref().unwrap();
    (&step.status, managed.transition_to.as_deref())
}

const LEAVES: (&str, Option<&str>) = ("completed", Some("second"));
const STAYS: (&str, Option<&str>) = ("condition_not_met", None);

#[rstest]
#[case::as_old(json!({"min_index_age": "1000ms"}), LEAVES)]
#[case::younger(json!({"min_index_age": "1001ms"}), STAYS)]
#[case::as_many_documents(json!({"min_doc_count": 3}), LEAVES)]
#[case::fewer_documents(json!({"min_doc_count": 4}), STAYS)]
#[case::rolled_over_as_long_ago(json!({"min_rollover_age": "500ms"}), LEAVES)]
#[case::rolled_over_later(json!({"min_rollover_age": "501ms"}), STAYS)]
fn a_condition_is_met_from_its_limit_on(
    #[case] conditions: Value,
    #[case] expected: (&str, Option<&str>),
) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, meta) = engine(dir.path());
    assert_eq!(status(&checked(&engine, &meta, &conditions)), expected);
}

#[rstest]
#[case::as_large(0, LEAVES)]
#[case::smaller(1, STAYS)]
fn a_size_is_met_from_its_limit_on(#[case] more: u64, #[case] expected: (&str, Option<&str>)) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, meta) = engine(dir.path());
    let (_, _, bytes) = engine.stats_of("logs").unwrap();
    let conditions = json!({"min_size": format!("{}b", bytes + more)});
    assert_eq!(status(&checked(&engine, &meta, &conditions)), expected);
}

/// Its documents cannot be counted, its age can.
#[rstest]
#[case::age(json!({"min_index_age": "1ms"}), LEAVES)]
#[case::documents(json!({"min_doc_count": 1}), ("failed", None))]
#[case::size(json!({"min_size": "1b"}), ("failed", None))]
fn a_closed_index_leaves_by_its_age_only(
    #[case] conditions: Value,
    #[case] expected: (&str, Option<&str>),
) {
    let dir = tempfile::tempdir().unwrap();
    let (engine, mut meta) = engine(dir.path());
    meta.closed = true;
    assert_eq!(status(&checked(&engine, &meta, &conditions)), expected);
}
