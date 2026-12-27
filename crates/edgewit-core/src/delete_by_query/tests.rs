use std::{path::Path, sync::Arc};

use rstest::rstest;

use super::*;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    mapping::Mappings,
};

/// An engine whose index `docs` has `count` documents that a search finds, `n` their id.
fn engine(dir: &Path, count: u64) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("docs").unwrap();
    meta.settings.number_of_replicas = 0;
    let mapping = serde_json::json!({"properties": {"n": {"type": "long"}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    engine.catalog().create(meta).unwrap();
    for n in 1..=count {
        write(&engine, n, Change::Index(format!(r#"{{"n":{n}}}"#)));
    }
    engine.refresh("docs").unwrap();
    engine
}

fn write(engine: &Engine, id: u64, change: Change) {
    let (targets, _) = engine.search_targets("docs").unwrap();
    let decide: Decide<'_> = Box::new(move |_| Ok(change));
    let written = targets[0].1.write_batch(vec![(id.to_string(), decide)]);
    assert!(written[0].is_ok());
}

fn source(engine: &Engine, id: &str) -> Option<String> {
    let (targets, _) = engine.search_targets("docs").unwrap();
    targets[0].1.get(id).unwrap().map(|doc| doc.source)
}

fn everything(engine: &Engine, rewrite: Rewrite, proceed: bool) -> Deleted {
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let request = Request {
        rewrite,
        query: Query::MatchAll { boost: 1.0 },
        max_docs: None,
        proceed,
    };
    run((&targets, &filters), &request, false, &Progress::default()).unwrap()
}

#[rstest]
#[case::delete(Rewrite::Delete, (1, 0))]
#[case::update(Rewrite::Update, (0, 1))]
fn a_document_written_since_the_search_conflicts_and_stays(
    #[case] rewrite: Rewrite,
    #[case] (deleted, updated): (u64, u64),
    #[values(false, true)] proceed: bool,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), 3);
    write(&engine, 1, Change::Index(r#"{"n":10}"#.to_owned()));
    write(&engine, 2, Change::Delete);

    let done = everything(&engine, rewrite, proceed);

    assert_eq!((done.total, done.version_conflicts), (3, 2));
    assert_eq!((done.deleted, done.updated), (deleted, updated));
    assert_eq!(source(&engine, "1").as_deref(), Some(r#"{"n":10}"#));
    assert_eq!(source(&engine, "2"), None);
    let reasons: Vec<&str> = done
        .conflicts
        .iter()
        .map(|(_, error)| error.reason.as_str())
        .collect();
    let changed = "[1]: version conflict, required seqNo [0], primary term [1]. current document has seqNo [3] and primary term [1]";
    let gone =
        "[2]: version conflict, required seqNo [1], primary term [1]. but no document was found";
    let stated: &[&str] = if proceed { &[] } else { &[changed, gone] };
    assert_eq!(reasons, stated);
}

#[test]
fn a_conflict_stops_the_request_after_its_batch() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), BATCH_SIZE as u64 + 1);
    write(&engine, 1, Change::Delete);

    let stopped = everything(&engine, Rewrite::Delete, false);

    let first = BATCH_SIZE as u64;
    assert_eq!((stopped.total, stopped.batches), (first + 1, 1));
    assert_eq!((stopped.deleted, stopped.version_conflicts), (first - 1, 1));
}

/// Without `_source` (ADR 0365) documents can be deleted, but not written again.
#[test]
fn documents_without_a_source_are_deleted_and_not_updated() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), 1);
    let off = |meta: &mut IndexMeta| {
        meta.mappings.source.enabled = false;
        Ok(())
    };
    engine.catalog().update(&["docs".to_owned()], off).unwrap();
    let ask = |rewrite| {
        let (targets, filters) = engine.search_targets("docs").unwrap();
        let request = Request {
            rewrite,
            query: Query::MatchAll { boost: 1.0 },
            max_docs: None,
            proceed: false,
        };
        run((&targets, &filters), &request, false, &Progress::default())
    };

    let refused = ask(Rewrite::Update).unwrap_err();
    assert_eq!(
        refused.kind,
        crate::error::ErrorKind::IllegalArgumentException
    );
    assert_eq!(ask(Rewrite::Delete).unwrap().deleted, 1);
}
