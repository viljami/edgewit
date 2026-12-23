//! The change feed as a restricted user reads it (ADR 0171).

use std::{path::Path, sync::Arc};

use rstest::rstest;
use serde_json::json;

use super::super::{Engine, index_from};
use crate::{
    catalog::{Catalog, IndexMeta},
    changes::{MAX_BYTES, MAX_SIZE, Page, Position},
    error::IndexError,
    restrict::Restriction,
    search::{query, request},
    shard::{Change, Feed},
    wal::Op,
};

/// `logs` with 40 documents in two segments, `_seq_no` and id 0 to 39, the even ones kirk's; then 4 and 5 are deleted.
fn engine(dir: &Path) -> Engine {
    let engine = Engine::new(Arc::new(Catalog::open(dir).unwrap()), dir, 15 << 20);
    let body = json!({"mappings": {"properties": {"owner": {"type": "keyword"}}}});
    let meta = index_from("logs", body.to_string().as_bytes()).unwrap();
    engine.catalog().create(meta).unwrap();
    engine.recover().unwrap();
    let write = |id: usize, change: fn(usize) -> Change| {
        let (_, shard) = engine.index_for("logs", &id.to_string()).unwrap();
        shard.write(&id.to_string(), |_| Ok(change(id))).unwrap();
    };
    for id in 0..40 {
        write(id, |id| {
            let owner = ["kirk", "spock"][id % 2];
            Change::Index(json!({"owner": owner, "ssn": id}).to_string())
        });
        if id == 19 {
            engine.refresh("logs").unwrap();
        }
    }
    write(4, |_| Change::Delete);
    write(5, |_| Change::Delete);
    engine.refresh("logs").unwrap();
    engine
}

fn read(engine: &Engine, since: &str, size: usize, query: Option<&str>) -> Page {
    let restriction = |_: &IndexMeta| -> Result<Option<Restriction>, IndexError> {
        let parse = |text: &str| query::parse(&request::body(text.as_bytes())?.expect("a query"));
        let queries = query.map(parse).transpose()?.into_iter().collect();
        Ok(Some(Restriction::new(queries, &[vec!["~ssn".to_owned()]])))
    };
    let (_, page) = engine
        .changes("logs", Some(since), size, restriction)
        .unwrap();
    page
}

fn ids(page: &Page) -> Vec<usize> {
    let ids = page.changes.iter().map(|change| &change.record.id);
    ids.map(|id| id.parse().expect("id")).collect()
}

#[rstest]
#[case::kirk("kirk", (0..40).step_by(2).filter(|id| *id != 4).collect(), 21)]
#[case::spock("spock", (1..40).step_by(2).filter(|id| *id != 5).collect(), 21)]
#[case::nobody("bones", vec![], 40)]
fn a_query_hides_the_documents_it_does_not_match_and_every_delete(
    #[case] owner: &str,
    #[case] expected: Vec<usize>,
    #[case] hidden: usize,
) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let query = json!({"term": {"owner": owner}}).to_string();

    let page = read(&engine, "0", MAX_SIZE, Some(&query));

    assert_eq!(ids(&page), expected);
    assert_eq!(page.hidden, hidden);
    assert_eq!(page.next.to_string(), "42");
    for change in &page.changes {
        let source = change.record.source.as_deref();
        assert_eq!(source, Some(&*json!({"owner": owner}).to_string()));
    }
}

/// What a node answers another about its shard names no hidden change either.
#[test]
fn a_shard_tells_only_that_there_are_hidden_changes() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let meta = engine.catalog().get("logs").unwrap();
    let body = request::body(br#"{"term": {"owner": "kirk"}}"#).unwrap();
    let query = query::parse(&body.expect("a query")).unwrap();
    let restriction = Restriction::new(vec![query], &[]);
    let from = Position::new(0, 0);

    let read = engine
        .shard_feed(&meta, 0, (from, MAX_SIZE), Some(&restriction))
        .unwrap();

    let Feed::Read(read) = read else {
        panic!("expected changes: {read:?}");
    };
    assert_eq!(read.hidden.len(), 21);
    for record in &read.records {
        let named = !record.id.is_empty() || record.source.is_some();
        assert_eq!(named, !read.hidden.contains(&record.seq_no), "{record:?}");
    }
}

#[test]
fn a_restriction_of_fields_alone_hides_no_change() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());

    let page = read(&engine, "38", MAX_SIZE, None);

    assert_eq!(ids(&page), [38, 39, 4, 5]);
    assert_eq!(page.changes[3].record.op, Op::Delete);
    assert_eq!(page.hidden, 0);
}

#[test]
fn pages_of_a_restricted_user_hold_every_visible_change_once() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let (mut since, mut seen, mut hidden) = ("0".to_owned(), Vec::new(), 0);

    for _ in 0..6 {
        let page = read(&engine, &since, 7, Some(r#"{"term": {"owner": "kirk"}}"#));
        assert!(page.changes.len() + page.hidden <= 7);
        seen.extend(ids(&page));
        hidden += page.hidden;
        since = page.next.to_string();
    }

    let kirks: Vec<usize> = (0..40).step_by(2).filter(|id| *id != 4).collect();
    assert_eq!((seen, hidden, since.as_str()), (kirks, 21, "42"));
}

/// A read of large documents would take as much memory as they do, whatever the node has. The rest is on the next pages.
#[test]
fn a_page_of_large_documents_ends_early() {
    let dir = tempfile::tempdir().unwrap();
    let engine = Engine::new(
        Arc::new(Catalog::open(dir.path()).unwrap()),
        dir.path(),
        15 << 20,
    );
    let body = json!({
        "settings": {"number_of_shards": 2},
        "mappings": {"properties": {"text": {"type": "keyword", "index": false, "doc_values": false}}},
    });
    let meta = index_from("logs", body.to_string().as_bytes()).unwrap();
    engine.catalog().create(meta).unwrap();
    engine.recover().unwrap();
    // Three of these pass the share of a shard.
    let large = json!({"text": "x".repeat(MAX_BYTES / 2 / 5 * 2)}).to_string();
    for id in 0..10 {
        let (_, shard) = engine.index_for("logs", &id.to_string()).unwrap();
        let change = Change::Index(large.clone());
        shard.write(&id.to_string(), |_| Ok(change)).unwrap();
    }
    engine.refresh("logs").unwrap();

    let (mut since, mut seen, mut lengths) = (None, Vec::new(), Vec::new());
    loop {
        let restriction = |_: &IndexMeta| Ok(None);
        let (_, page) = engine
            .changes("logs", since.as_deref(), MAX_SIZE, restriction)
            .unwrap();
        if page.changes.is_empty() {
            break;
        }
        seen.extend(ids(&page));
        lengths.push(page.changes.len());
        since = Some(page.next.to_string());
    }

    seen.sort_unstable();
    assert_eq!(seen, (0..10).collect::<Vec<_>>());
    assert!(lengths.len() > 1, "{lengths:?}");
    assert!(lengths.iter().all(|length| *length <= 6), "{lengths:?}");
}
