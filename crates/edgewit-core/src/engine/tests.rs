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
    let (_, shard) = engine.index_for(index, id).unwrap();
    let source = source.to_owned();
    shard
        .write(id, |_| Ok(Change::Index(source)))
        .unwrap()
        .outcome
}

fn source(engine: &Engine, index: &str, id: &str) -> Option<String> {
    let (_, shard) = engine.read_index_for(index, id).unwrap();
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
fn counting_documents_makes_no_files_for_an_index_never_written_to() {
    let dir = tempfile::tempdir().unwrap();
    let first = engine(dir.path());
    first.recover().unwrap();
    let idle = create(&first, "idle");
    let written = create(&first, "written");
    put(&first, "written", "1", "{}");
    first.refresh("written").unwrap();
    drop(first);

    let second = engine(dir.path());
    second.recover().unwrap();

    assert_eq!(docs(&second, &idle), 0);
    assert!(!dir.path().join("indices").join(&idle.uuid).exists());
    assert_eq!(docs(&second, &written), 1);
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
        .indices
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

const DAY: i64 = 86_400_000;
const NOW: i64 = 1_800_000_000_000;

/// An index whose documents expire after one day, by `@timestamp`.
fn timed(engine: &Engine, name: &str) -> IndexMeta {
    let mut meta = IndexMeta::new(name).unwrap();
    meta.settings.retention_days = Some(1);
    meta.mappings = crate::mapping::Mappings::parse(
        &serde_json::json!({"properties": {"@timestamp": {"type": "date"}}}),
    )
    .unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    meta
}

fn at(millis: i64) -> String {
    format!(r#"{{"@timestamp":{millis}}}"#)
}

fn segments(engine: &Engine, index: &str) -> usize {
    let (_, shard) = engine.index_for(index, "0").unwrap();
    shard.searcher().segment_readers().len()
}

fn opstamp(dir: &Path, meta: &IndexMeta) -> u64 {
    let tantivy = dir.join("indices").join(&meta.uuid).join("tantivy");
    tantivy::Index::open_in_dir(tantivy)
        .unwrap()
        .load_metas()
        .unwrap()
        .opstamp
}

#[test]
fn expire_drops_whole_old_segments_and_keeps_recent_and_untimed_documents() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = timed(&engine, "logs");
    put(&engine, "logs", "old1", &at(NOW - 10 * DAY));
    put(&engine, "logs", "old2", &at(NOW - 9 * DAY));
    engine.refresh("logs").unwrap();
    put(&engine, "logs", "old3", &at(NOW - 2 * DAY));
    put(&engine, "logs", "new", &at(NOW - DAY / 2));
    put(&engine, "logs", "untimed", "{}");
    engine.refresh("logs").unwrap();
    assert_eq!(segments(&engine, "logs"), 2);

    assert_eq!(engine.expire(NOW), vec![("logs".to_owned(), 3)]);

    for id in ["old1", "old2", "old3"] {
        assert_eq!(source(&engine, "logs", id), None, "{id}");
    }
    assert_eq!(source(&engine, "logs", "new"), Some(at(NOW - DAY / 2)));
    assert_eq!(source(&engine, "logs", "untimed"), Some("{}".to_owned()));
    assert_eq!(segments(&engine, "logs"), 1, "the all-old segment is gone");

    let before = opstamp(dir.path(), &meta);
    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(
        opstamp(dir.path(), &meta),
        before,
        "nothing expired, nothing committed"
    );
}

#[test]
fn expire_keeps_a_document_with_any_recent_timestamp() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    timed(&engine, "logs");
    let both = format!(r#"{{"@timestamp":[{},{}]}}"#, NOW - 10 * DAY, NOW);
    put(&engine, "logs", "both", &both);
    engine.refresh("logs").unwrap();

    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(source(&engine, "logs", "both"), Some(both));
}

#[test]
fn expire_sees_writes_not_yet_refreshed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    timed(&engine, "logs");
    put(&engine, "logs", "old", &at(NOW - 10 * DAY));

    assert_eq!(engine.expire(NOW), vec![("logs".to_owned(), 1)]);
    assert_eq!(source(&engine, "logs", "old"), None);
}

#[test]
fn expire_leaves_indices_without_retention_alone() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("keep").unwrap();
    meta.mappings = crate::mapping::Mappings::parse(
        &serde_json::json!({"properties": {"@timestamp": {"type": "date"}}}),
    )
    .unwrap();
    engine.catalog().create(meta).unwrap();
    put(&engine, "keep", "old", &at(NOW - 10 * DAY));
    engine.refresh("keep").unwrap();

    assert_eq!(engine.expire(NOW), Vec::new());
    assert_eq!(source(&engine, "keep", "old"), Some(at(NOW - 10 * DAY)));
}

/// An index of `shards` shards holding the documents `0`..`count`, each `{"t":"fox"}`, refreshed.
fn sharded(engine: &Engine, shards: u32, count: u32) -> IndexMeta {
    let mut meta = IndexMeta::new("many").unwrap();
    meta.settings.number_of_shards = shards;
    meta.mappings = crate::mapping::Mappings::parse(
        &serde_json::json!({"properties": {"t": {"type": "text"}}}),
    )
    .unwrap();
    engine.catalog().create(meta.clone()).unwrap();
    for id in 0..count {
        put(engine, "many", &id.to_string(), r#"{"t":"fox"}"#);
    }
    engine.refresh("many").unwrap();
    meta
}

#[test]
fn documents_go_to_the_shard_opensearch_routes_them_to() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = sharded(&engine, 3, 30);
    let mut counts = [0_u64; 3];
    for (_, shard) in engine.targets("many").unwrap() {
        counts[usize::try_from(shard.number()).unwrap()] = shard.searcher().num_docs();
    }
    let mut expected = [0_u64; 3];
    for id in 0..30 {
        expected[usize::try_from(
            crate::routing::Placement::new(3).shard(&id.to_string(), None),
        )
        .unwrap()] += 1;
    }
    assert_eq!(counts, expected);
    assert!(counts.iter().all(|count| *count > 0), "{counts:?}");
    assert!(
        dir.path()
            .join("indices")
            .join(&meta.uuid)
            .join("shards")
            .join("2")
            .is_dir()
    );
}

#[test]
fn every_shard_is_recovered_after_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    {
        let first = engine(dir.path());
        first.recover().unwrap();
        sharded(&first, 4, 20);
    }
    let second = engine(dir.path());
    second.recover().unwrap();
    for id in 0..20 {
        assert_eq!(
            source(&second, "many", &id.to_string()).as_deref(),
            Some(r#"{"t":"fox"}"#),
            "{id}"
        );
    }
    let (_, docs, _) = second.stats_of("many").unwrap();
    assert_eq!(docs, 20);
}

#[test]
fn a_search_reduces_every_shard_and_dfs_scores_as_one_shard() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    sharded(&engine, 5, 7);
    let body = crate::json_tree::parse(r#"{"query":{"match":{"t":"fox"}}}"#).unwrap();
    let mut request = crate::search::request::search(Some(&body), None, None).unwrap();
    let targets = engine.targets("many").unwrap();
    assert_eq!(targets.len(), 5);
    let scores = |request: &crate::search::request::SearchRequest| -> Vec<f64> {
        let result = crate::search::search(&targets, request).unwrap();
        assert_eq!(result.total, Some((7, true)));
        assert_eq!(result.shards, 5);
        result
            .hits
            .iter()
            .map(|hit| hit["_score"].as_f64().unwrap())
            .collect()
    };
    let per_shard = scores(&request);
    request.dfs = true;
    let global = scores(&request);
    assert!(
        per_shard
            .windows(2)
            .any(|pair| pair[0].to_bits() != pair[1].to_bits()),
        "{per_shard:?}"
    );
    assert!(
        global
            .windows(2)
            .all(|pair| pair[0].to_bits() == pair[1].to_bits()),
        "{global:?}"
    );
}

#[test]
fn a_copy_given_away_is_not_opened_again_while_its_files_go() {
    use std::{
        collections::HashSet,
        sync::atomic::{AtomicBool, Ordering},
    };
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = create(&engine, "moving");
    let given_away = AtomicBool::new(false);
    std::thread::scope(|scope| {
        let writers: Vec<_> = (0..4)
            .map(|_| {
                scope.spawn(|| {
                    while !given_away.load(Ordering::Relaxed) {
                        if let Err(err) = engine.index_for("moving", "1") {
                            assert_eq!(err.kind, ErrorKind::UnavailableShardsException, "{err:?}");
                        }
                    }
                })
            })
            .collect();
        // The cluster gives the copy to this node and takes it away again, as when a primary moves.
        for _ in 0..2000 {
            engine.set_local_shards(Some(HashSet::from([(meta.uuid.clone(), 0)])));
            engine.set_local_shards(Some(HashSet::new()));
            engine.drop_copy(&meta, 0);
        }
        given_away.store(true, Ordering::Relaxed);
        for writer in writers {
            writer.join().unwrap();
        }
    });
    let error = engine.index_for("moving", "1").unwrap_err();
    assert_eq!(error.kind, ErrorKind::UnavailableShardsException);
    assert!(
        !dir.path()
            .join("indices")
            .join(&meta.uuid)
            .join("tantivy")
            .exists()
    );
}

#[test]
fn a_request_that_opened_a_copy_before_it_was_replaced_refreshes_it_and_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    engine.recover().unwrap();
    let meta = create(&engine, "copied");
    put(&engine, "copied", "old", r#"{"n":1}"#);
    let (_, opened_before) = engine.index_for("copied", "old").unwrap();

    engine
        .restore_replica(&meta.uuid, 0, &[record("new")], 1, (1, None))
        .unwrap();

    opened_before.refresh().unwrap();
    assert_eq!(opened_before.force_merge(1).unwrap(), 0);
    let refused = opened_before
        .write("late", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap_err();
    assert_eq!(refused.kind, ErrorKind::UnavailableShardsException);
    let replaced = "this copy of the shard was replaced";
    assert_eq!(opened_before.snapshot().unwrap_err().to_string(), replaced);
    let lacks = opened_before.lacks(&opened_before.checkpoint(), |_| None);
    assert_eq!(lacks.unwrap_err().reason, replaced);
    assert!(opened_before.get("old").unwrap().is_some());

    engine.refresh("copied").unwrap();
    let sources = ["old", "late", "new"].map(|id| source(&engine, "copied", id));
    assert_eq!(sources, [None, None, Some(r#"{"n":2}"#.to_owned())]);
}

/// A write of document `id`, as a primary sends it.
fn record(id: &str) -> crate::wal::Record {
    crate::wal::Record {
        seq_no: 0,
        version: 1,
        op: crate::wal::Op::Index,
        id: id.to_owned(),
        source: Some(r#"{"n":2}"#.to_owned()),
        routing: None,
    }
}

/// The searchable documents of the shards of `meta` that have files.
fn docs(engine: &Engine, meta: &IndexMeta) -> u64 {
    let shards = engine.written(meta).unwrap();
    shards
        .iter()
        .map(|(_, shard)| shard.searcher().num_docs())
        .sum()
}
