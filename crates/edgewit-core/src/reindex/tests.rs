use std::{path::Path, sync::Arc, time::Duration};

use rstest::rstest;

use super::*;
use crate::{
    bulk::{self, Item},
    catalog::{Catalog, IndexMeta},
    mapping::{MappingUpdate, Mappings},
    painless,
    progress::Rate,
    shard::Outcome,
};

/// An engine with `src` holding documents 1 to 5 (`n` is the id) and an empty `dst`.
fn engine(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    for name in ["src", "dst"] {
        let mut meta = IndexMeta::new(name).unwrap();
        meta.settings.number_of_replicas = 0;
        meta.mappings =
            Mappings::parse(&serde_json::json!({"properties": {"n": {"type": "long"}}})).unwrap();
        engine.catalog().create(meta).unwrap();
    }
    let operations = (1..=5)
        .map(|n| Operation {
            action: Action::Index,
            index: "src".into(),
            id: Some(n.to_string()),
            payload: Payload::Source(format!(r#"{{"n":{n}}}"#)),
            pipeline: None,
            if_match: IfMatch::default(),
            routing: None,
        })
        .collect();
    let items = bulk::execute(&engine, operations, true, &|_, _| Ok(())).unwrap();
    assert!(items.iter().all(|item| item.result.is_ok()));
    engine
}

/// What a search of `src` reads.
fn source(engine: &Engine) -> (Vec<Target>, Filters) {
    engine.search_targets("src").unwrap()
}

fn request(create: bool, max_docs: Option<u64>) -> Request {
    Request {
        source: "src".into(),
        search: SearchRequest::default(),
        size: 2,
        max_docs,
        proceed: false,
        dest: "dst".into(),
        create,
        script: None,
        pipeline: None,
        routing: Routing::default(),
        whole: false,
        versions: crate::if_version::IfVersion::default(),
    }
}

/// Writes through `_bulk` on `engine`, as a single node does.
fn applied(engine: &Engine, operations: Vec<Operation>) -> Result<Vec<Applied>, IndexError> {
    let items = bulk::execute(engine, operations, true, &|_, _| Ok(()))?;
    Ok(items
        .into_iter()
        .map(|item: Item| match item.result {
            Ok(written) if written.outcome == Outcome::Created => Applied::Created,
            Ok(written) if written.outcome == Outcome::Noop => Applied::Noop,
            Ok(written) if matches!(written.outcome, Outcome::Deleted | Outcome::NotFound) => {
                Applied::Deleted
            }
            Ok(_) => Applied::Updated,
            Err(error) => Applied::Failed(Failure {
                index: item.index,
                id: item.id,
                kind: error.kind.as_str().into(),
                reason: error.reason,
                status: 409,
            }),
        })
        .collect())
}

#[test]
fn reindex_copies_every_match_in_batches_and_then_updates() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let first = run(
        &engine,
        source(&engine),
        &request(false, None),
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();
    assert_eq!(
        (first.total, first.created, first.updated, first.batches),
        (5, 5, 0, 3)
    );
    let (dst, _) = engine.search_targets("dst").unwrap();
    assert_eq!(dst[0].1.get("4").unwrap().unwrap().source, r#"{"n":4}"#);
    let again = run(
        &engine,
        source(&engine),
        &request(false, Some(3)),
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();
    assert_eq!((again.total, again.created, again.updated), (3, 0, 3));
}

#[test]
fn op_type_create_stops_at_the_first_existing_document_unless_conflicts_proceed() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    run(
        &engine,
        source(&engine),
        &request(false, Some(1)),
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();
    let stopped = run(
        &engine,
        source(&engine),
        &request(true, None),
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();
    assert_eq!(stopped.version_conflicts, 1);
    assert_eq!(stopped.failures.len(), 1);
    assert_eq!(stopped.failures[0].kind, CONFLICT);
    let proceeding = Request {
        proceed: true,
        ..request(true, None)
    };
    let done = run(
        &engine,
        source(&engine),
        &proceeding,
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();
    assert_eq!(
        (done.created, done.version_conflicts, done.failures.len()),
        (4 - stopped.created, 1 + stopped.created, 0)
    );
}

#[test]
fn progress_shows_the_counters_and_a_cancel_stops_before_the_next_batch() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let progress = Progress::default();

    let stopped = run(
        &engine,
        source(&engine),
        &request(false, None),
        &progress,
        &mut |ops| {
            progress.cancel();
            applied(&engine, ops)
        },
    )
    .unwrap();

    assert!(stopped.cancelled);
    assert_eq!((stopped.total, stopped.created, stopped.batches), (5, 2, 1));
    assert_eq!(
        progress.status(),
        Status {
            total: 5,
            created: 2,
            batches: 1,
            ..Status::default()
        }
    );
}

/// What the mappings leave out of `_source` stays behind, but for a resize; an index without `_source` has nothing to copy.
#[rstest]
#[case::cut(r#"{"excludes": ["n"]}"#, false, Ok("{}"))]
#[case::whole(r#"{"excludes": ["n"]}"#, true, Ok(r#"{"n":1}"#))]
#[case::none(r#"{"enabled": false}"#, false, Err("[src][1] didn't store _source"))]
#[case::none_whole(r#"{"enabled": false}"#, true, Ok(r#"{"n":1}"#))]
fn a_copy_has_what_the_mappings_show(
    #[case] shown: &str,
    #[case] whole: bool,
    #[case] expected: Result<&str, &str>,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let mappings = format!(r#"{{"_source": {shown}}}"#);
    let update = MappingUpdate::from_body(mappings.as_bytes()).unwrap();
    let catalog = engine.catalog();
    catalog
        .update_resolved("src", None, |meta| meta.merge_mappings(&update))
        .unwrap();
    let mut request = request(true, Some(1));
    request.whole = whole;
    let mut copied = Vec::new();
    let done = run(
        &engine,
        source(&engine),
        &request,
        &Progress::default(),
        &mut |ops| {
            copied.extend(ops.iter().map(|op| op.payload.clone()));
            applied(&engine, ops)
        },
    );
    match expected {
        Ok(text) => {
            done.unwrap();
            assert_eq!(copied, [Payload::Source(text.to_owned())]);
        }
        Err(reason) => assert_eq!(done.unwrap_err().reason, reason),
    }
}

#[rstest]
#[case::every_document(None, 500)]
#[case::not_after_the_last_wanted(Some(4), 200)]
fn a_batch_is_followed_by_a_wait(#[case] max_docs: Option<u64>, #[case] waited: u64) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let progress = Progress::default();
    progress.pace().set(Rate::new(10.0).unwrap());

    let request = request(false, max_docs);
    run(&engine, source(&engine), &request, &progress, &mut |ops| {
        applied(&engine, ops)
    })
    .unwrap();

    let throttle = progress.pace().throttle();
    assert_eq!(throttle.waited, Duration::from_millis(waited));
}

#[test]
fn a_script_changes_what_is_copied() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let source_text = "if (ctx._source.n == 1) { ctx.op = 'noop' } \
        else if (ctx._source.n == 2) { ctx.op = 'delete' } \
        else { ctx._id = 'x' + ctx._id; ctx._source.n += 10 }";
    let script = painless::node(&serde_json::json!(source_text).to_string()).unwrap();
    let request = Request {
        script: painless::read_loosely(&script).unwrap(),
        ..request(false, None)
    };

    let done = run(
        &engine,
        source(&engine),
        &request,
        &Progress::default(),
        &mut |ops| applied(&engine, ops),
    )
    .unwrap();

    assert_eq!((done.total, done.created), (5, 3));
    assert_eq!((done.noops, done.deleted, done.updated), (1, 1, 0));
    let (dst, _) = engine.search_targets("dst").unwrap();
    let copy = dst[0].1.get("x4").unwrap().unwrap();
    assert_eq!(copy.source, r#"{"n":14}"#);
    // It is deleted from the index that the copies go to, where it may not be yet.
    let (src, _) = engine.search_targets("src").unwrap();
    assert!(src[0].1.get("2").unwrap().is_some());
}
