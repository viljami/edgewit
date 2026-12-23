//! What was written since a position, from segments with a `_seq_no` column and from those made before it.

use std::path::Path;

use rstest::rstest;
use tantivy::Index;

use super::{
    super::{SEQ_NO, Store, StoredDoc, schema},
    column,
};
use crate::mapping::Mappings;

const MEMORY: usize = 15 << 20;

fn write(store: &mut Store, seq_no: u64, id: &str) {
    let doc = StoredDoc {
        source: "{}".to_owned(),
        version: 1,
        seq_no,
        routing: None,
    };
    store.put(id, &doc, &[]).expect("written");
}

/// An index in `dir` with today's schema, but for a `_seq_no` that is only stored.
fn before_the_column(dir: &Path) {
    std::fs::create_dir_all(dir).expect("dir");
    let (today, _) = schema::fixed();
    let mut fields: Vec<serde_json::Value> =
        serde_json::from_value(serde_json::to_value(&today).expect("schema")).expect("fields");
    for field in &mut fields {
        if field["name"] == SEQ_NO {
            field["options"]["fast"] = false.into();
        }
    }
    let schema = serde_json::from_value(fields.into()).expect("schema");
    Index::create_in_dir(dir, schema).expect("created");
}

/// The `_seq_no`s written since `from`, sorted.
fn since(store: &mut Store, from: u64) -> Vec<u64> {
    let searcher = store.searcher();
    let mut found: Vec<u64> = store
        .written_since(&searcher, from)
        .expect("read")
        .into_iter()
        .map(|(seq_no, address)| {
            let (_, doc) = store.doc_at(&searcher, address).expect("document");
            assert_eq!(doc.seq_no, seq_no);
            seq_no
        })
        .collect();
    found.sort_unstable();
    found
}

#[rstest]
#[case::with_the_column(false)]
#[case::before_the_column(true)]
fn a_read_finds_what_was_written_since(#[case] old: bool) {
    let dir = tempfile::tempdir().expect("dir");
    let path = dir.path().join("tantivy");
    if old {
        before_the_column(&path);
    }
    let (mut store, _) = Store::open(&path, MEMORY, &Mappings::default()).expect("opens");
    let field = store.index.schema().get_field(SEQ_NO).expect("field");
    assert_eq!(store.index.schema().get_field_entry(field).is_fast(), !old);
    for (seq_no, id) in [(0, "a"), (1, "b"), (2, "c")] {
        write(&mut store, seq_no, id);
    }
    store.commit(3).expect("commit");
    write(&mut store, 3, "a");
    write(&mut store, 4, "d");
    store.commit(5).expect("commit");
    for reader in store.searcher().segment_readers() {
        assert_eq!(column(reader).is_none(), old);
    }

    for (from, expected) in [
        (0, vec![1, 2, 3, 4]),
        (2, vec![2, 3, 4]),
        (4, vec![4]),
        (5, vec![]),
        // Once a segment is known to be older, an earlier position still reads it.
        (1, vec![1, 2, 3, 4]),
    ] {
        assert_eq!(since(&mut store, from), expected, "since {from}");
    }
}
