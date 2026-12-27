//! What a write's pipelines may do where they run in a cluster (ADR 0157).

use std::sync::Arc;

use edgewit_core::{
    bulk::{Action, Operation, Payload},
    catalog::Catalog,
    engine::Engine,
    error::ErrorKind,
    if_match::IfMatch,
    ingest::store::Pipelines,
};
use rstest::rstest;
use serde_json::{Value, json};
use tempfile::TempDir;

use crate::{
    auto_create::AutoCreate,
    ingest::{
        Ingest, Stage,
        apply::{Ingested, Prepared, ROOM, Write},
        models::Asker,
    },
    pressure::{Held, Pressure},
};

/// Pipeline `p` with `processors`, at `stage`.
fn ingest(stage: Stage, processors: &Value) -> (Ingest, Engine, TempDir) {
    let dir = tempfile::tempdir().expect("data dir");
    let catalog = Catalog::open(dir.path()).expect("catalog");
    let engine = Engine::new(Arc::new(catalog), dir.path(), 15 << 20);
    engine.recover().expect("recover");
    let pipelines = Pipelines::new(dir.path());
    pipelines
        .put("p", json!({"processors": processors}))
        .expect("a pipeline");
    let ingest = Ingest {
        pipelines: Arc::new(pipelines),
        stage,
        auto_create: AutoCreate::coordinating(&Arc::default()),
        caller: None,
        held: None,
        models: Asker(Arc::default()),
    };
    (ingest, engine, dir)
}

#[rstest]
#[case::unrouted(Stage::Unrouted, "_index", Ok(("moved", "1", Some("r"), r#"{"a":1}"#)))]
#[case::unrouted_id(Stage::Unrouted, "_id", Ok(("logs", "moved", Some("r"), r#"{"a":1}"#)))]
#[case::unrouted_routing(Stage::Unrouted, "_routing", Ok(("logs", "1", Some("moved"), r#"{"a":1}"#)))]
#[case::shard(Stage::Shard, "a", Ok(("logs", "1", Some("r"), r#"{"a":"moved"}"#)))]
#[case::shard_index(Stage::Shard, "_index", Err(()))]
#[case::shard_id(Stage::Shard, "_id", Err(()))]
#[case::shard_routing(Stage::Shard, "_routing", Ok(("logs", "1", Some("r"), r#"{"a":1}"#)))]
#[case::done(Stage::Done, "a", Ok(("logs", "1", Some("r"), r#"{"a":1}"#)))]
fn a_pipeline_changes_what_its_stage_allows(
    #[case] stage: Stage,
    #[case] field: &str,
    #[case] expected: Result<(&str, &str, Option<&str>, &str), ()>,
) {
    let set = json!([{"set": {"field": field, "value": "moved"}}]);
    let (ingest, engine, _dir) = ingest(stage, &set);
    let write = Write {
        index: "logs",
        id: Some("1"),
        routing: Some("r"),
        source: r#"{"a":1}"#,
        pipeline: Some("p"),
    };
    let expected = expected.map(|(index, id, routing, source)| {
        Prepared::Write(Ingested {
            index: index.to_owned(),
            id: Some(id.to_owned()),
            routing: routing.map(str::to_owned),
            source: source.to_owned(),
        })
    });
    let prepared = ingest.prepare(&engine, write, &mut ROOM.clone());
    let found = prepared.map(|(prepared, _)| prepared).map_err(|error| {
        assert!(error.reason.contains("7.13 or later"), "{}", error.reason);
    });
    assert_eq!(found, expected);
}

/// Each would make a `_bulk` body that is refused as a whole.
#[rstest]
#[case::longest(&"x".repeat(512), true)]
#[case::too_long(&"x".repeat(513), false)]
fn an_id_that_is_refused_ends_its_operation_alone(#[case] id: &str, #[case] kept: bool) {
    let (ingest, engine, _dir) = ingest(Stage::Unrouted, &json!([]));
    let operation = |id: &str| Operation {
        action: Action::Index,
        index: "logs".to_owned(),
        id: Some(id.to_owned()),
        payload: Payload::Source("{}".to_owned()),
        pipeline: None,
        if_match: IfMatch::default(),
        routing: None,
    };
    let mut batch = ingest.operations(&engine, vec![operation("1"), operation(id)], None);

    batch.check_ids();

    let written: Vec<usize> = batch
        .write
        .iter()
        .map(|((position, _), _)| *position)
        .collect();
    assert_eq!(written, if kept { vec![0, 1] } else { vec![0] });
    assert_eq!(batch.done.len(), usize::from(!kept));
    if let Some((position, done)) = batch.done.pop() {
        assert_eq!(position, (1, 0));
        assert_eq!(done.render()["index"]["status"], 400);
    }
}

/// What the documents of a request may be split into is shared by them.
#[test]
fn a_request_has_room_for_so_many_split_bytes() {
    let split = json!([{"split_document": {"field": "parts"}}]);
    let (ingest, engine, _dir) = ingest(Stage::Unrouted, &split);
    let source = json!({"parts": [1, 2, 3], "text": "x".repeat(100)}).to_string();
    let write = Write {
        index: "logs",
        id: Some("1"),
        routing: None,
        source: &source,
        pipeline: Some("p"),
    };
    let mut room = 1000;
    let first = ingest.prepare(&engine, write, &mut room);
    assert!(matches!(first, Ok((Prepared::Split(parts), _)) if parts.len() == 3));
    assert!((1..700).contains(&room), "{room} left");
    let error = (0..3)
        .find_map(|_| ingest.prepare(&engine, write, &mut room).err())
        .expect("no room");
    assert_eq!(
        error.kind,
        ErrorKind::RejectedExecutionException,
        "{error:?}"
    );
}

/// What a write's documents are split into counts with the bodies of all the writes in flight.
#[test]
fn split_bytes_count_in_the_nodes_memory_until_the_write_ends() {
    let split = json!([{"split_document": {"field": "parts"}}]);
    let (mut ingest, engine, _dir) = ingest(Stage::Unrouted, &split);
    let pressure = Arc::new(Pressure::new("1000b"));
    let current = || pressure.stats()["memory"]["current"]["coordinating_in_bytes"].clone();
    let held = Arc::new(Held::new(
        Arc::clone(&pressure),
        crate::pressure::Stage::Coordinating,
    ));
    held.add(100).expect("the body");
    ingest.held = Some(held);
    let source = json!({"parts": [1, 2, 3], "text": "x".repeat(100)}).to_string();
    let write = Write {
        index: "logs",
        id: Some("1"),
        routing: None,
        source: &source,
        pipeline: Some("p"),
    };

    let mut room = ROOM;
    ingest
        .prepare(&engine, write, &mut room)
        .expect("room for one");
    assert!(ROOM - room > 300, "{room} left");
    assert_eq!(current(), 100 + ROOM - room);

    let error = (0..3)
        .find_map(|_| ingest.prepare(&engine, write, &mut room).err())
        .expect("no room");
    assert_eq!(
        error.kind,
        ErrorKind::RejectedExecutionException,
        "{error:?}"
    );
    drop(ingest);
    assert_eq!(current(), 0);
}
