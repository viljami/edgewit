use std::sync::Arc;

use axum::extract::FromRef;
use edgewit_core::{catalog::Catalog, error::ErrorKind, ingestion::Next};
use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::*;
use crate::{node::Node, state::AppState};

struct World {
    engine: Arc<Engine>,
    ingest: Ingest,
    _dir: TempDir,
}

#[fixture]
fn world() -> World {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Arc::new(Engine::new(catalog, dir.path(), 15 << 20));
    engine.recover().unwrap();
    let node = Arc::new(Node::default());
    let ingest = Ingest::from_ref(&AppState {
        engine: Arc::clone(&engine),
        tasks: Arc::new(crate::tasks::Tasks::new(&node.id)),
        node,
        cluster: None,
        contexts: Arc::default(),
    });
    World {
        engine,
        ingest,
        _dir: dir,
    }
}

impl World {
    /// An index with a number `n` that does `on_error` with a message that fails, after the pipeline of `processors`.
    fn index(&self, on_error: &str, processors: &Value) -> IndexMeta {
        let mut settings = json!({
            "index.replication.type": "SEGMENT",
            "index.ingestion_source.type": "kafka",
            "index.ingestion_source.error_strategy": on_error,
        });
        if !processors.is_null() {
            let pipeline = json!({"processors": processors});
            self.ingest.pipelines.put("p", pipeline).unwrap();
            settings["index.final_pipeline"] = "p".into();
        }
        let mappings = json!({"dynamic": false, "properties": {"n": {"type": "long"}}});
        let body = json!({"settings": settings, "mappings": mappings});
        crate::indices::create_index(&self.engine, "i", body.to_string().as_bytes()).unwrap();
        self.engine.catalog().get("i").unwrap()
    }

    fn take(&self, meta: &IndexMeta, payloads: &[&str], tries: u32) -> Taken {
        let records = payloads.iter().zip(0..);
        let records: Vec<Record> = records
            .map(|(payload, offset)| Record {
                number: offset.to_string(),
                next: Next::Offset(offset + 1),
                timestamp: 1000,
                value: Some(payload.as_bytes().to_vec().into()),
            })
            .collect();
        take((&self.engine, &self.ingest), (meta, 0), &records, tries)
    }

    fn source(&self, id: &str) -> Option<String> {
        let (_, shard) = self.engine.read_index_for("i", id).unwrap();
        shard.get(id).unwrap().map(|doc| doc.source)
    }
}

/// Why the reader does not go on.
fn why(taken: &Taken) -> Option<(&'static str, &str)> {
    taken.stuck.as_ref().map(|stuck| match stuck {
        Stuck::Retry(error) => ("retry", error.reason.as_str()),
        Stuck::Unreadable(error) => ("unreadable", error.reason.as_str()),
    })
}

const GOOD: &str = r#"{"_id":"a","_source":{"n":1}}"#;
const LAST: &str = r#"{"_id":"z","_source":{"n":9}}"#;
const LATE: &str = r#"{"_id":"a","_op_type":"create","_source":{"n":2}}"#;
const NAMELESS: &str = r#"{"_op_type":"delete"}"#;
const NO_NUMBER: &str = r#"{"_id":"b","_source":{"n":"x"}}"#;
const NO_SOURCE: &str = r#"{"_id":"b"}"#;
const NO_ACTION: &str = r#"{"_id":"b","_op_type":"x"}"#;

/// The counts of a message that failed.
fn failed(dropped: u64) -> Counts {
    Counts {
        processed: 1,
        failed: 1,
        dropped,
        ..Counts::default()
    }
}

#[rstest]
#[case::dropping("drop")]
#[case::blocking("block")]
fn what_is_no_failure_is_left_behind(world: World, #[case] on_error: &str) {
    let meta = world.index(on_error, &Value::Null);
    let taken = world.take(&meta, &[GOOD, LATE, NAMELESS, LAST], 0);
    assert_eq!(why(&taken), None);
    assert_eq!(taken.count, 4);
    let expected = Counts {
        processed: 4,
        conflicts: 1,
        invalid: 1,
        ..Counts::default()
    };
    assert_eq!(taken.counts, expected);
    assert_eq!(world.source("a").as_deref(), Some(r#"{"n":1}"#));
    assert!(world.source("z").is_some());
}

#[rstest]
#[case::unreadable("x", Counts { unreadable: 1, unreadable_dropped: 1, ..Counts::default() })]
#[case::invalid(NO_SOURCE, Counts { invalid: 1, ..failed(1) })]
#[case::refused(NO_ACTION, failed(1))]
#[case::not_indexed(NO_NUMBER, failed(1))]
fn a_bad_message_is_dropped(world: World, #[case] bad: &str, #[case] mut expected: Counts) {
    let meta = world.index("drop", &Value::Null);
    let taken = world.take(&meta, &[GOOD, bad, LAST], 0);
    assert_eq!(why(&taken), None);
    assert_eq!(taken.count, 3);
    expected.processed += 2;
    assert_eq!(taken.counts, expected);
    assert!(world.source("a").is_some() && world.source("z").is_some());
}

#[rstest]
#[case::unreadable("x", "unreadable", Counts { unreadable: 1, ..Counts::default() })]
#[case::invalid(NO_SOURCE, "retry", Counts { invalid: 1, ..failed(0) })]
#[case::refused(NO_ACTION, "retry", failed(0))]
#[case::not_indexed(NO_NUMBER, "retry", failed(0))]
fn a_bad_message_blocks_those_after_it(
    world: World,
    #[case] bad: &str,
    #[case] kind: &str,
    #[case] mut expected: Counts,
) {
    let meta = world.index("block", &Value::Null);
    let taken = world.take(&meta, &[GOOD, bad, LAST, "x"], 5);
    assert_eq!(why(&taken).unwrap().0, kind);
    assert_eq!(taken.count, 1);
    expected.processed += 1;
    assert_eq!(taken.counts, expected);
    assert!(world.source("a").is_some());
    assert_eq!(world.source("z"), None);
}

#[rstest]
fn what_the_node_refuses_is_never_dropped(world: World) {
    let mut meta = world.index("drop", &Value::Null);
    meta.settings.read_only_allow_delete = true;
    let taken = world.take(&meta, &["x", GOOD, LAST], 9);
    assert_eq!(why(&taken).unwrap().0, "retry");
    assert_eq!(taken.count, 1);
    let expected = Counts {
        unreadable: 1,
        unreadable_dropped: 1,
        ..failed(0)
    };
    assert_eq!(taken.counts, expected);
}

#[rstest]
#[case::io(ErrorKind::IoException, true)]
#[case::blocked(ErrorKind::ClusterBlockException, true)]
#[case::too_much(ErrorKind::RejectedExecutionException, true)]
#[case::mapping(ErrorKind::MapperParsingException, false)]
fn failures_of_the_node(#[case] kind: ErrorKind, #[case] expected: bool) {
    assert_eq!(is_of_node(&IndexError::of(kind, "x")), expected);
}

#[rstest]
fn the_final_pipeline_changes_documents(world: World) {
    let processors = json!([
        {"convert": {"field": "x", "type": "integer", "ignore_missing": true, "on_failure": [{"drop": {}}]}},
        {"set": {"field": "seen", "value": true}},
    ]);
    let meta = world.index("block", &processors);
    let delete = r#"{"_id":"c","_op_type":"delete"}"#;
    let taken = world.take(&meta, &[GOOD, FAILS, delete, LAST], 0);
    assert_eq!(why(&taken), None);
    assert_eq!(taken.count, 4);
    assert_eq!(taken.counts.processed, 4);
    assert_eq!(taken.counts.pipeline_runs, 3);
    assert_eq!(taken.counts.pipeline_dropped, 1);
    assert_eq!(taken.counts.failed, 0);
    assert_eq!(world.source("a").as_deref(), Some(r#"{"n":1,"seen":true}"#));
    assert_eq!(world.source("b"), None);
}

/// A pipeline that fails for [`FAILS`].
fn failing() -> Value {
    json!([{"convert": {"field": "x", "type": "integer", "ignore_missing": true}}])
}

/// The document whose `x` is no number.
const FAILS: &str = r#"{"_id":"b","_source":{"x":"q"}}"#;

#[rstest]
#[case::first(0, 0)]
#[case::again(1, 0)]
#[case::for_the_last_time(2, 1)]
fn a_failure_of_the_pipeline_may_pass(world: World, #[case] tries: u32, #[case] dropped: u64) {
    let meta = world.index("drop", &failing());
    let taken = world.take(&meta, &[FAILS, LAST], tries);
    assert_eq!(taken.stuck.is_none(), dropped == 1);
    assert_eq!(taken.counts.pipeline_failed, 1);
    assert_eq!(taken.counts.dropped, dropped);
    // It failed as often as it is said to only when it is the first.
    let taken = world.take(&meta, &[GOOD, FAILS], 2);
    assert_eq!((taken.count, taken.stuck.is_some()), (1, true));
}

#[rstest]
fn a_failure_of_the_pipeline_blocks_those_after_it(world: World) {
    let meta = world.index("block", &failing());
    let taken = world.take(&meta, &[GOOD, FAILS, LAST], 0);
    assert_eq!(taken.count, 1);
    assert_eq!(why(&taken).unwrap().0, "retry");
    assert!(world.source("a").is_some());
    assert_eq!(world.source("z"), None);
}

#[rstest]
#[case::id("_id", "other")]
#[case::index("_index", "other")]
#[case::routing("_routing", "x")]
fn a_pipeline_moves_no_document(world: World, #[case] field: &str, #[case] value: &str) {
    let set = json!({"field": field, "value": "{{to}}", "ignore_empty_value": true});
    let processors = json!([{ "set": set }]);
    let meta = world.index("drop", &processors);
    let moved = json!({"_id": "a", "_source": {"to": value}}).to_string();
    // A pipeline that names another index fails, which is tried again first.
    let taken = world.take(&meta, &[&moved, LAST], 2);
    assert_eq!((taken.count, taken.counts.dropped), (2, 1));
    assert_eq!(world.source("a"), None);
    assert_eq!(world.source("other"), None);
    assert!(!world.engine.catalog().contains("other"));
    assert!(world.source("z").is_some());
}

#[test]
fn time_is_counted_in_milliseconds() {
    assert_eq!(millis(Duration::from_secs(2)), 2000);
}
