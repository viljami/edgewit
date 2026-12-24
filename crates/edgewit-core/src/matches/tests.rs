use std::sync::Arc;

use super::*;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    mapping::Mappings,
    shard::{Change, Decide},
};

fn write(target: &Target, id: &str, source: &str) {
    let source = source.to_owned();
    let decide: Decide<'_> = Box::new(move |_| Ok(Change::Index(source)));
    let written = target.1.write_batch(vec![(id.to_owned(), decide)]);
    assert!(written[0].is_ok());
}

/// The ids and sources of what `query` finds on `target`, one batch per line.
fn read(found: &Matches, size: usize) -> Vec<Vec<(String, String)>> {
    let batches = found.batches(size, |(id, doc)| (id, doc.source));
    batches.collect::<io::Result<_>>().unwrap()
}

fn pair(id: &str, source: &str) -> (String, String) {
    (id.to_owned(), source.to_owned())
}

#[test]
fn documents_are_read_as_the_query_saw_them() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("docs").unwrap();
    let mapping = serde_json::json!({"properties": {"n": {"type": "byte"}}});
    meta.mappings = Mappings::parse(&mapping).unwrap();
    engine.catalog().create(meta).unwrap();
    let (targets, filters) = engine.search_targets("docs").unwrap();
    let target = &targets[0];
    for id in ["1", "2", "3"] {
        write(target, id, r#"{"n":1}"#);
    }
    engine.refresh("docs").unwrap();
    let every = Query::MatchAll { boost: 1.0 };
    let found = |limit| Matches::of(target, &every, &filters, limit).unwrap();

    let before = found(u64::MAX);
    write(target, "1", r#"{"n":2}"#);
    let unrefreshed = found(1);
    engine.refresh("docs").unwrap();
    let after = found(u64::MAX);

    let old = |id| pair(id, r#"{"n":1}"#);
    assert_eq!(before.total(), 3);
    assert_eq!(read(&before, 2), [vec![old("1"), old("2")], vec![old("3")]]);
    assert_eq!(unrefreshed.total(), 1);
    assert_eq!(read(&unrefreshed, 2), [vec![old("1")]]);
    let mut now = read(&after, 3).concat();
    now.sort();
    assert_eq!(now, [pair("1", r#"{"n":2}"#), old("2"), old("3")]);
    let (first, ignored) = before.first().unwrap().unwrap();
    assert_eq!((first.version, first.source.as_str()), (1, r#"{"n":1}"#));
    assert!(ignored.is_empty());
    assert!(found(0).first().unwrap().is_none());
}
