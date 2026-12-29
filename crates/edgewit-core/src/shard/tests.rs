use std::path::Path;

use super::*;
use crate::error::ErrorKind;

const MEMORY: usize = 15 << 20;

fn open(dir: &Path) -> Shard {
    Shard::open(dir, MEMORY, &crate::mapping::Mappings::default()).unwrap()
}

fn index(shard: &Shard, id: &str, source: &str) -> Written {
    let source = source.to_owned();
    shard.write(id, |_| Ok(Change::Index(source))).unwrap()
}

fn delete(shard: &Shard, id: &str) -> Written {
    shard.write(id, |_| Ok(Change::Delete)).unwrap()
}

fn written(outcome: Outcome, version: u64, seq_no: u64) -> Written {
    Written {
        outcome,
        version,
        seq_no,
        primary_term: 1,
        copies: u64::from(outcome != Outcome::Noop),
    }
}

fn source(shard: &Shard, id: &str) -> Option<String> {
    shard.get(id).unwrap().map(|doc| doc.source)
}

#[test]
fn versions_count_per_document_and_seq_nos_per_index() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Created, 1, 0));
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Updated, 2, 1));
    assert_eq!(index(&shard, "2", "{}"), written(Outcome::Created, 1, 2));
    assert_eq!(delete(&shard, "1"), written(Outcome::Deleted, 3, 3));
    assert_eq!(delete(&shard, "1"), written(Outcome::NotFound, 4, 4));
    assert_eq!(delete(&shard, "3"), written(Outcome::NotFound, 1, 5));
    assert_eq!(index(&shard, "1", "{}"), written(Outcome::Created, 5, 6));
    assert_eq!(index(&shard, "3", "{}"), written(Outcome::Created, 2, 7));
}

#[test]
fn get_is_real_time_before_and_after_a_refresh() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"x":1}"#);
    assert_eq!(source(&shard, "a").as_deref(), Some(r#"{"x":1}"#));
    shard.refresh().unwrap();
    assert_eq!(
        shard.get("a").unwrap(),
        Some(StoredDoc {
            source: r#"{"x":1}"#.to_owned(),
            version: 1,
            seq_no: 0,
            routing: None,
        })
    );
    delete(&shard, "a");
    assert_eq!(source(&shard, "a"), None);
    shard.refresh().unwrap();
    assert_eq!(source(&shard, "a"), None);
    assert_eq!(index(&shard, "a", "{}"), written(Outcome::Created, 3, 2));
}

#[test]
fn a_refused_change_writes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    let error = shard
        .write("a", |current| {
            Err(IndexError::document_exists(
                "a",
                current.unwrap().version,
                "i",
                "u",
            ))
        })
        .unwrap_err();
    assert_eq!(error.kind, ErrorKind::VersionConflictEngineException);
    assert_eq!(index(&shard, "b", "{}"), written(Outcome::Created, 1, 1));
}

#[test]
fn a_noop_keeps_version_and_seq_no() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    index(&shard, "b", "{}");
    let noop = shard.write("a", |_| Ok(Change::Noop)).unwrap();
    assert_eq!(noop, written(Outcome::Noop, 1, 0));
    assert_eq!(index(&shard, "c", "{}"), written(Outcome::Created, 1, 2));
}

#[test]
fn acknowledged_writes_survive_a_crash_without_a_commit() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", r#"{"v":1}"#);
    shard.refresh().unwrap();
    index(&shard, "a", r#"{"v":2}"#);
    index(&shard, "b", r#"{"v":3}"#);
    delete(&shard, "b");
    // Dropping without a commit is what kill -9 leaves: tantivy has only the first write, the WAL the rest.
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(
        shard.get("a").unwrap(),
        Some(StoredDoc {
            source: r#"{"v":2}"#.to_owned(),
            version: 2,
            seq_no: 1,
            routing: None,
        })
    );
    assert_eq!(source(&shard, "b"), None);
    assert_eq!(index(&shard, "c", "{}"), written(Outcome::Created, 1, 4));
}

#[test]
fn recovery_commits_so_the_next_start_replays_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    drop(shard);
    drop(open(dir.path()));

    let (_, records) = Wal::open(&dir.path().join("wal")).unwrap();
    assert!(records.is_empty());
    let shard = open(dir.path());
    assert_eq!(index(&shard, "a", "{}"), written(Outcome::Updated, 2, 1));
}

#[test]
fn refresh_if_due_waits_for_the_interval() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "a", "{}");
    shard.refresh_if_due(None).unwrap();
    shard.refresh_if_due(Some(Duration::from_hours(1))).unwrap();
    assert!(!shard.lock().live.is_empty(), "not due yet");
    shard.refresh_if_due(Some(Duration::ZERO)).unwrap();
    assert!(shard.lock().live.is_empty(), "committed");
    assert_eq!(source(&shard, "a").as_deref(), Some("{}"));
}

#[test]
fn the_writer_lives_only_until_the_next_commit() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    assert!(!shard.lock().store.has_writer(), "no writer after open");
    index(&shard, "a", "{}");
    assert!(shard.lock().store.has_writer());
    shard.refresh().unwrap();
    assert!(!shard.lock().store.has_writer(), "closed by the commit");
    assert_eq!(source(&shard, "a").as_deref(), Some("{}"));
}

fn put_op(id: &str, source: &str) -> (String, Decide<'static>) {
    let source = source.to_owned();
    (id.to_owned(), Box::new(move |_| Ok(Change::Index(source))))
}

fn delete_op(id: &str) -> (String, Decide<'static>) {
    (id.to_owned(), Box::new(|_| Ok(Change::Delete)))
}

#[test]
fn a_batch_sees_its_own_earlier_operations() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "x", "{}");
    let results = shard.write_batch(vec![
        put_op("a", "1"),
        put_op("a", "2"),
        delete_op("a"),
        put_op("a", "3"),
        delete_op("never"),
        (
            "x".to_owned(),
            Box::new(|current: Option<&StoredDoc>| {
                Err(IndexError::document_exists(
                    "x",
                    current.unwrap().version,
                    "i",
                    "u",
                ))
            }),
        ),
        delete_op("x"),
    ]);
    let outcomes: Vec<Result<Written, ErrorKind>> = results
        .into_iter()
        .map(|result| result.map_err(|error| error.kind))
        .collect();
    assert_eq!(
        outcomes,
        [
            Ok(written(Outcome::Created, 1, 1)),
            Ok(written(Outcome::Updated, 2, 2)),
            Ok(written(Outcome::Deleted, 3, 3)),
            Ok(written(Outcome::Created, 4, 4)),
            Ok(written(Outcome::NotFound, 1, 5)),
            Err(ErrorKind::VersionConflictEngineException),
            Ok(written(Outcome::Deleted, 2, 6)),
        ]
    );
    assert_eq!(source(&shard, "a").as_deref(), Some("3"));
    assert_eq!(
        index(&shard, "never", "{}"),
        written(Outcome::Created, 2, 7)
    );
}

#[test]
fn a_batch_is_one_wal_append_that_survives_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    let ops = (0..100)
        .map(|n| put_op(&n.to_string(), &format!("{{\"n\":{n}}}")))
        .collect();
    assert!(shard.write_batch(ops).iter().all(Result::is_ok));
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(source(&shard, "99").as_deref(), Some(r#"{"n":99}"#));
    assert_eq!(
        index(&shard, "next", "{}"),
        written(Outcome::Created, 1, 100)
    );
}

fn generated_op(id: &str, source: &str) -> Write<'static> {
    let source = source.to_owned();
    Write {
        id: id.to_owned(),
        decide: Box::new(move |current: Option<&StoredDoc>| {
            assert!(current.is_none(), "a generated id has no document yet");
            Ok(Change::Index(source))
        }),
        generated: true,
        routing: None,
        keeps_routing: false,
        reads: false,
    }
}

#[test]
fn generated_ids_create_documents_that_read_search_and_survive_a_restart() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    let results = shard.write_all(vec![
        generated_op("g1", "{\"n\":1}"),
        generated_op("g2", "{}"),
    ]);
    let outcomes: Vec<Written> = results.into_iter().map(Result::unwrap).collect();
    assert_eq!(
        outcomes,
        vec![
            written(Outcome::Created, 1, 0),
            written(Outcome::Created, 1, 1)
        ]
    );
    assert_eq!(source(&shard, "g1").as_deref(), Some("{\"n\":1}"));
    shard.refresh().unwrap();
    assert_eq!(shard.searcher().num_docs(), 2);
    // A later write to the same id is the client's: it replaces the document.
    assert_eq!(index(&shard, "g1", "{}"), written(Outcome::Updated, 2, 2));
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(shard.searcher().num_docs(), 2);
    assert_eq!(source(&shard, "g1").as_deref(), Some("{}"));
}

#[test]
fn a_generated_write_replayed_from_the_wal_is_indexed_once() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    assert!(shard.write_all(vec![generated_op("g", "{}")])[0].is_ok());
    // Dropped without a refresh: the next open replays the WAL.
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(shard.searcher().num_docs(), 1);
    assert_eq!(source(&shard, "g").as_deref(), Some("{}"));
}

#[test]
fn a_routed_document_keeps_its_routing_through_a_refresh_and_a_crash() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    let index_routed = |id: &str, source: &str| {
        let source = source.to_owned();
        shard
            .write_routed(id, Some("user-7".to_owned()), |_| Ok(Change::Index(source)))
            .unwrap()
    };
    index_routed("a", r#"{"v":1}"#);
    shard.refresh().unwrap();
    index_routed("b", r#"{"v":2}"#);
    index(&shard, "c", r#"{"v":3}"#);
    let routing = |shard: &Shard, id: &str| shard.get(id).unwrap().and_then(|doc| doc.routing);
    assert_eq!(routing(&shard, "a").as_deref(), Some("user-7"));
    assert_eq!(routing(&shard, "b").as_deref(), Some("user-7"));
    drop(shard);

    let shard = open(dir.path());
    assert_eq!(
        shard.get("b").unwrap(),
        Some(StoredDoc {
            source: r#"{"v":2}"#.to_owned(),
            version: 1,
            seq_no: 1,
            routing: Some("user-7".to_owned()),
        })
    );
    assert_eq!(routing(&shard, "a").as_deref(), Some("user-7"));
    assert_eq!(routing(&shard, "c"), None);
    let (records, _) = shard.snapshot().unwrap();
    let records: Vec<_> = records.iter().map(Result::unwrap).collect();
    let routed: Vec<(&str, Option<&str>)> = records
        .iter()
        .map(|record| (record.id.as_str(), record.routing.as_deref()))
        .collect();
    assert!(routed.contains(&("a", Some("user-7"))));
    assert!(routed.contains(&("c", None)));
}

/// A write holds the shard's lock while it syncs the WAL, for as long as the disk takes (#329).
#[test]
fn a_search_does_not_wait_for_a_write() {
    let dir = tempfile::tempdir().unwrap();
    let shard = open(dir.path());
    index(&shard, "1", "{}");
    shard.refresh().unwrap();
    let (read, seen) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        shard
            .write("2", |_| {
                scope.spawn(|| {
                    let searcher = shard.searcher();
                    let bases = shard.bases(&searcher).unwrap();
                    let (_, pinned) = shard.pin();
                    let _ = shard.schema_fields();
                    shard.use_mappings(&crate::mapping::Mappings::default());
                    read.send((searcher.num_docs(), bases, pinned.num_docs()))
                });
                let read = seen.recv_timeout(Duration::from_secs(10));
                assert_eq!(read, Ok((1, vec![0], 1)), "a search waited for the write");
                Ok(Change::Index("{}".to_owned()))
            })
            .unwrap();
    });
    assert_eq!(shard.searcher().num_docs(), 1);
    shard.refresh().unwrap();
    assert_eq!(shard.searcher().num_docs(), 2);
}

/// `_ignored` is the same from memory, from the index and after a restart.
#[test]
fn a_document_names_what_it_ignored_wherever_it_is_read_from() {
    let dir = tempfile::tempdir().unwrap();
    let mut mappings = crate::mapping::Mappings::parse(&serde_json::json!({
        "properties": {"n": {"type": "long"}, "at": {"type": "date"}, "ip": {"type": "ip"}}
    }))
    .unwrap();
    mappings.skips.malformed = true;
    let open = || Shard::open(dir.path(), MEMORY, &mappings).unwrap();
    let names = |shard: &Shard, id: &str| shard.get_shown(id).unwrap().map(|(_, names)| names);
    let expected = Some(vec!["at".to_owned(), "ip".to_owned(), "n".to_owned()]);

    let shard = open();
    index(&shard, "a", r#"{"n": "x", "at": ["y", "z"], "ip": "?"}"#);
    index(&shard, "b", r#"{"n": 1}"#);
    delete(&shard, "c");
    let live = names(&shard, "a");
    assert_eq!(names(&shard, "c"), None);
    drop(shard);

    let shard = open();
    shard.refresh().unwrap();
    assert_eq!(names(&shard, "a"), live);
    assert_eq!(names(&shard, "b"), Some(Vec::new()));
    assert_eq!(names(&shard, "c"), None);
    let mut sorted = live;
    if let Some(names) = &mut sorted {
        names.sort_unstable();
    }
    assert_eq!(sorted, expected);
}
