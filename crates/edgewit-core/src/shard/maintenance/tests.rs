//! `_forcemerge` on a shard.

use crate::shard::{Change, Shard};

#[test]
fn force_merge_leaves_the_segments_asked_for_and_every_document() {
    let dir = tempfile::tempdir().unwrap();
    let shard = Shard::open(dir.path(), 15 << 20, &crate::mapping::Mappings::default()).unwrap();
    for id in ["1", "2", "3", "4"] {
        shard
            .write(id, |_| Ok(Change::Index(format!(r#"{{"id":{id}}}"#))))
            .unwrap();
        shard.refresh().unwrap();
    }
    let segments = || shard.searcher().segment_readers().len();
    assert_eq!(segments(), 4);
    let before = shard.pin().1;

    assert_eq!(shard.force_merge(2).unwrap(), 2);
    assert_eq!(shard.force_merge(1).unwrap(), 1);

    assert_eq!(segments(), 1);
    assert_eq!(shard.searcher().num_docs(), 4);
    assert_eq!(before.segment_readers().len(), 4);
    assert_eq!(before.num_docs(), 4);
    assert!(shard.get("3").unwrap().is_some());
    let segments = shard.segments().unwrap();
    assert_eq!(segments.len(), 1);
    assert_eq!((segments[0].docs, segments[0].deleted), (4, 0));
    assert!(segments[0].bytes > 0);
    assert!(super::segment_version().starts_with("0."));
}

#[test]
fn force_merge_commits_writes_first() {
    let dir = tempfile::tempdir().unwrap();
    let shard = Shard::open(dir.path(), 15 << 20, &crate::mapping::Mappings::default()).unwrap();
    shard
        .write("1", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();

    assert_eq!(shard.force_merge(1).unwrap(), 1);

    assert_eq!(shard.searcher().num_docs(), 1);
}
