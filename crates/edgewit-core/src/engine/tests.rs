use std::{fs, path::Path, sync::Arc};

use super::*;
use crate::{
    error::ErrorKind,
    shard::{Change, Outcome},
};

const MEMORY: usize = 15 << 20;

fn engine(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    Engine::new(catalog, dir, MEMORY)
}

fn create(engine: &Engine, name: &str) -> IndexMeta {
    let meta = IndexMeta::new(name).unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    meta
}

fn put(engine: &Engine, index: &str, id: &str, source: &str) -> Outcome {
    let (_, shard) = engine.index(index).unwrap();
    let source = source.to_owned();
    shard
        .write(id, |_| Ok(Change::Index(source)))
        .unwrap()
        .outcome
}

fn source(engine: &Engine, index: &str, id: &str) -> Option<String> {
    let (_, shard) = engine.index(index).unwrap();
    shard.get(id).unwrap().map(|doc| doc.source)
}

#[test]
fn document_apis_wait_for_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    create(&engine, "a");
    assert_eq!(
        engine.index("a").unwrap_err().kind,
        ErrorKind::ClusterBlockException
    );
    assert_eq!(
        engine.refresh("a").unwrap_err().kind,
        ErrorKind::ClusterBlockException
    );
    engine.recover().unwrap();
    assert!(engine.is_recovered());
    engine.index("a").unwrap();
}

#[test]
fn a_missing_index_is_reported_as_document_apis_do() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let error = engine.index("missing").unwrap_err();
    assert_eq!(error.kind, ErrorKind::IndexNotFoundException);
    assert_eq!(
        error.resource_type,
        Some(crate::error::ResourceType::IndexExpression)
    );
}

#[test]
fn documents_survive_a_restart_and_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let first = engine(dir.path());
    first.recover().unwrap();
    create(&first, "a");
    put(&first, "a", "1", r#"{"x":1}"#);
    drop(first);

    let second = engine(dir.path());
    second.recover().unwrap();
    assert_eq!(source(&second, "a", "1").as_deref(), Some(r#"{"x":1}"#));
}

#[test]
fn deleting_an_index_deletes_its_documents() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let old = create(&engine, "a");
    put(&engine, "a", "1", "{}");
    assert!(dir.path().join("indices").join(&old.uuid).exists());

    assert_eq!(engine.delete_indices("a").unwrap(), ["a"]);
    assert!(!dir.path().join("indices").join(&old.uuid).exists());
    create(&engine, "a");
    assert_eq!(source(&engine, "a", "1"), None);
    assert_eq!(put(&engine, "a", "1", "{}"), Outcome::Created);
}

#[test]
fn recovery_removes_directories_of_unknown_indices() {
    let dir = tempfile::tempdir().unwrap();
    let stray = dir.path().join("indices").join("no-such-uuid");
    fs::create_dir_all(stray.join("wal")).unwrap();
    let engine = engine(dir.path());
    create(&engine, "kept");
    engine.recover().unwrap();
    assert!(!stray.exists());
    assert_eq!(fs::read_dir(dir.path().join("indices")).unwrap().count(), 0);
}

#[test]
fn recovery_opens_only_indices_with_something_to_replay() {
    let dir = tempfile::tempdir().unwrap();
    let first = engine(dir.path());
    first.recover().unwrap();
    create(&first, "idle");
    create(&first, "committed");
    create(&first, "pending");
    put(&first, "committed", "1", "{}");
    first.refresh("committed").unwrap();
    put(&first, "pending", "1", r#"{"p":1}"#);
    drop(first);

    let second = engine(dir.path());
    second.recover().unwrap();
    assert_eq!(second.open_shards(), 1, "only [pending] had WAL records");
    assert_eq!(
        source(&second, "pending", "1").as_deref(),
        Some(r#"{"p":1}"#)
    );
    assert_eq!(source(&second, "committed", "1").as_deref(), Some("{}"));
    assert_eq!(source(&second, "idle", "1"), None);
}

#[test]
fn refresh_resolves_expressions() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    create(&engine, "logs-1");
    create(&engine, "logs-2");
    let names: Vec<String> = engine
        .refresh("logs-*")
        .unwrap()
        .into_iter()
        .map(|meta| meta.name)
        .collect();
    assert_eq!(names, ["logs-1", "logs-2"]);
    assert_eq!(
        engine.refresh("nope").unwrap_err().kind,
        ErrorKind::IndexNotFoundException
    );
}

#[test]
fn commit_all_leaves_nothing_to_replay() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = create(&engine, "a");
    put(&engine, "a", "1", "{}");
    engine.commit_all().unwrap();
    let wal = dir.path().join("indices").join(&meta.uuid).join("wal");
    let (_, records) = crate::wal::Wal::open(&wal).unwrap();
    assert!(records.is_empty());
}
