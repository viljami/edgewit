use tantivy::{
    Index, IndexReader, IndexWriter,
    schema::{FAST, Schema},
};

use super::*;

/// An index with two segments that have the column `n`, and one more document in the second.
fn two_segments() -> (Index, IndexReader) {
    let mut schema = Schema::builder();
    let field = schema.add_u64_field("n", FAST);
    let index = Index::create_in_ram(schema.build());
    let mut writer: IndexWriter = index.writer_with_num_threads(1, 20_000_000).unwrap();
    writer.set_merge_policy(Box::new(tantivy::merge_policy::NoMergePolicy));
    for count in [1_u64, 2] {
        for n in 0..count {
            writer.add_document(tantivy::doc!(field => n)).unwrap();
        }
        writer.commit().unwrap();
    }
    let reader = index.reader().unwrap();
    (index, reader)
}

fn is_kept(segment: SegmentId) -> bool {
    shelf().get(segment, "n").is_some()
}

#[test]
fn columns_stay_open_while_a_shard_reads_their_segment() {
    let (_index, reader) = two_segments();
    let searcher = reader.searcher();
    let [first, second] = [0, 1].map(|at| searcher.segment_reader(at));
    assert_eq!(columns(first, "n").unwrap().len(), 1);
    assert!(!is_kept(first.segment_id()), "no shard reads it");

    let mut shard = Live::default();
    shard.follow(&searcher);
    let mut clone = Live::default();
    clone.follow(&searcher);
    let opened = columns(first, "n").unwrap();
    assert!(Arc::ptr_eq(&opened, &columns(first, "n").unwrap()));
    columns(second, "n").unwrap();

    clone.change(vec![second.segment_id()]);
    assert!(is_kept(first.segment_id()), "the shard still reads it");
    shard.change(vec![second.segment_id()]);
    assert!(!is_kept(first.segment_id()));
    assert!(is_kept(second.segment_id()));
    drop(shard);
    assert!(is_kept(second.segment_id()), "the clone still reads it");
    drop(clone);
    assert!(!is_kept(second.segment_id()));
}

#[test]
fn that_a_segment_has_no_such_column_is_kept_too() {
    let (_index, reader) = two_segments();
    let searcher = reader.searcher();
    let mut shard = Live::default();
    shard.follow(&searcher);
    let segment = searcher.segment_reader(0);
    assert!(columns(segment, "missing").unwrap().is_empty());
    let found = shelf().get(segment.segment_id(), "missing");
    assert_eq!(found.map(|found| found.len()), Some(0));
}

#[test]
fn a_full_shelf_starts_over() {
    let (_index, reader) = two_segments();
    let searcher = reader.searcher();
    let [first, second] = [0, 1].map(|at| searcher.segment_reader(at).segment_id());
    let opened = columns(searcher.segment_reader(0), "n").unwrap();
    let mut shelf = Shelf::default();
    shelf.keep(first, "n", &opened, 6, 10);
    assert!(shelf.get(first, "n").is_none(), "no shard reads it");
    shelf.read(first);
    shelf.read(second);
    shelf.keep(first, "n", &opened, 11, 10);
    assert!(shelf.get(first, "n").is_none(), "too large");
    shelf.keep(first, "n", &opened, 6, 10);
    shelf.keep(first, "n", &opened, 6, 20);
    assert_eq!(shelf.bytes, 6, "the same one counts once");
    shelf.keep(second, "n", &opened, 4, 10);
    assert!(shelf.get(first, "n").is_some());
    assert_eq!(shelf.bytes, 10);
    shelf.keep(second, "m", &opened, 1, 10);
    assert!(shelf.get(first, "n").is_none());
    assert!(shelf.get(second, "n").is_none());
    assert!(shelf.get(second, "m").is_some());
    assert_eq!(shelf.bytes, 1);
    shelf.leave(second);
    assert_eq!(shelf.bytes, 0);
}

#[test]
fn a_column_takes_more_with_more_documents() {
    let (_index, reader) = two_segments();
    let searcher = reader.searcher();
    let segment = searcher.segment_reader(1);
    let alone = size(segment, "n", 0);
    assert_eq!(alone, 1 + size_of::<Opened>() as u64);
    assert_eq!(size(segment, "n", 2), alone + 2 * 1024);
}
