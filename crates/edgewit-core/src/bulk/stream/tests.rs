use std::path::Path;

use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use super::*;
use crate::{
    bulk::Action, catalog::Catalog, engine::index_from, if_match::IfMatch, shard::Outcome,
};

fn engine(dir: &Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    engine
}

/// An index of two shards, with the number `n` and whatever else comes.
#[fixture]
fn stream() -> (TempDir, Engine, IndexMeta) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let body = json!({
        "settings": {"number_of_shards": 2},
        "mappings": {"dynamic": true, "properties": {"n": {"type": "long"}}},
    });
    let meta = index_from("i", body.to_string().as_bytes()).unwrap();
    engine.create_index(&meta).unwrap();
    (dir, engine, meta)
}

fn operation(action: Action, id: &str, source: &str) -> Operation {
    Operation {
        action,
        index: "i".to_owned(),
        id: Some(id.to_owned()),
        payload: match action {
            Action::Delete => Payload::None,
            _ => Payload::Source(source.to_owned()),
        },
        pipeline: None,
        routing: None,
        if_match: IfMatch::default(),
    }
}

fn index(id: &str, source: &str) -> Operation {
    operation(Action::Index, id, source)
}

/// What came of each operation: its outcome, or the kind of its error.
fn told(results: Vec<Result<Written, IndexError>>) -> Vec<Result<Outcome, ErrorKind>> {
    let results = results.into_iter();
    results
        .map(|result| {
            result
                .map(|written| written.outcome)
                .map_err(|error| error.kind)
        })
        .collect()
}

fn source(engine: &Engine, meta: &IndexMeta, number: u32, id: &str) -> Option<String> {
    let shard = engine.shard_of(meta, number).unwrap();
    shard.get(id).unwrap().map(|doc| doc.source)
}

#[rstest]
fn every_document_goes_to_the_shard_that_reads(stream: (TempDir, Engine, IndexMeta)) {
    let (_dir, engine, meta) = stream;
    let ids = ["a", "b", "c", "d", "e", "f"];
    let operations = ids.map(|id| index(id, r#"{"n":1}"#)).to_vec();
    let written = write(&engine, meta.clone(), 1, operations, false).unwrap();
    assert_eq!(told(written), [Ok(Outcome::Created); 6]);
    for id in ids {
        assert_eq!(source(&engine, &meta, 1, id).as_deref(), Some(r#"{"n":1}"#));
        assert_eq!(source(&engine, &meta, 0, id), None);
    }
}

#[rstest]
fn writes_of_one_document_keep_their_order(stream: (TempDir, Engine, IndexMeta)) {
    let (_dir, engine, meta) = stream;
    let operations = vec![
        index("a", r#"{"n":1}"#),
        index("a", r#"{"n":2}"#),
        operation(Action::Create, "a", r#"{"n":3}"#),
        operation(Action::Delete, "b", ""),
        index("b", r#"{"n":4}"#),
    ];
    let written = write(&engine, meta.clone(), 0, operations, false).unwrap();
    assert_eq!(
        told(written),
        [
            Ok(Outcome::Created),
            Ok(Outcome::Updated),
            Err(ErrorKind::VersionConflictEngineException),
            Ok(Outcome::NotFound),
            Ok(Outcome::Created),
        ]
    );
    assert_eq!(
        source(&engine, &meta, 0, "a").as_deref(),
        Some(r#"{"n":2}"#)
    );
}

#[rstest]
#[case::goes_on(false, 4)]
#[case::stops(true, 3)]
fn after_a_failure(
    stream: (TempDir, Engine, IndexMeta),
    #[case] stops: bool,
    #[case] results: usize,
) {
    let (_dir, engine, meta) = stream;
    write(&engine, meta.clone(), 0, vec![index("a", "{}")], true).unwrap();
    let operations = vec![
        // One that is late is no failure.
        operation(Action::Create, "a", "{}"),
        index("b", r#"{"n":1}"#),
        index("c", r#"{"n":"x"}"#),
        index("d", r#"{"n":1}"#),
    ];
    let written = write(&engine, meta.clone(), 0, operations, stops).unwrap();
    assert_eq!(written.len(), results);
    let failed = written
        .iter()
        .position(|result| result.as_ref().is_err_and(|error| !is_late(error)));
    assert_eq!(failed, Some(2));
    assert!(source(&engine, &meta, 0, "b").is_some());
    assert_eq!(source(&engine, &meta, 0, "d").is_some(), !stops);
}

#[rstest]
#[case::goes_on(false)]
#[case::stops(true)]
fn a_document_that_cannot_be_mapped_is_a_failure(
    stream: (TempDir, Engine, IndexMeta),
    #[case] stops: bool,
) {
    let (_dir, engine, meta) = stream;
    let operations = vec![
        index("a", r#"{"new":1}"#),
        index("b", r#"{"new":{"x":1}}"#),
        index("c", r#"{"n":1}"#),
    ];
    let written = write(&engine, meta.clone(), 0, operations, stops).unwrap();
    assert!(written[0].is_ok());
    assert!(written[1].is_err());
    assert_eq!(written.len(), if stops { 2 } else { 3 });
    let mapped = engine.catalog().get("i").unwrap();
    assert_eq!(source(&engine, &mapped, 0, "c").is_some(), !stops);
}

#[rstest]
fn a_block_refuses_them_all(stream: (TempDir, Engine, IndexMeta)) {
    let (_dir, engine, mut meta) = stream;
    meta.settings.read_only_allow_delete = true;
    let refused = write(&engine, meta, 0, vec![index("a", "{}")], false).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::ClusterBlockException);
}
