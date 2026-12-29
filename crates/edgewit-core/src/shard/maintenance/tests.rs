//! `_forcemerge` on a shard.

use std::path::{Path, PathBuf};

use rstest::rstest;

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

/// The one segment of four documents, one of them deleted, after a merge down to `max_segments`: its documents and
/// those deleted, and how many merges read how many documents.
#[rstest]
#[case::to_one(1, (3, 0), (1, 3))]
#[case::to_more_than_there_are(2, (3, 1), (0, 0))]
fn force_merge_to_one_segment_drops_deleted_documents(
    #[case] max_segments: usize,
    #[case] left: (u64, u64),
    #[case] merged: (u64, u64),
) {
    let dir = tempfile::tempdir().unwrap();
    let shard = Shard::open(dir.path(), 15 << 20, &crate::mapping::Mappings::default()).unwrap();
    for id in ["1", "2", "3", "4"] {
        shard
            .write(id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
    }
    shard.force_merge(1).unwrap();
    shard.write("2", |_| Ok(Change::Delete)).unwrap();

    assert_eq!(shard.force_merge(max_segments).unwrap(), 1);

    let segments = shard.segments().unwrap();
    assert_eq!((segments[0].docs, segments[0].deleted), left);
    let merges = shard.counters.snapshot().merges;
    assert_eq!((merges.times.total, merges.docs), merged);
    assert_eq!(shard.searcher().num_docs(), 3);
}

#[test]
fn force_merge_removes_the_files_of_the_old_segments() {
    let dir = tempfile::tempdir().unwrap();
    let shard = Shard::open(dir.path(), 15 << 20, &crate::mapping::Mappings::default()).unwrap();
    for id in ["1", "2"] {
        shard
            .write(id, |_| Ok(Change::Index("{}".to_owned())))
            .unwrap();
        shard.refresh().unwrap();
    }
    let stores = || {
        walk(dir.path())
            .iter()
            .filter(|path| path.extension().is_some_and(|kind| kind == "store"))
            .count()
    };
    assert_eq!(stores(), 2);

    shard.force_merge(1).unwrap();

    assert_eq!(stores(), 1);
    shard
        .write("3", |_| Ok(Change::Index("{}".to_owned())))
        .unwrap();
    shard.refresh().unwrap();
    assert_eq!(shard.searcher().num_docs(), 3);
}

/// Every file under `dir`.
fn walk(dir: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(dir)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .flat_map(|path| {
            if path.is_dir() {
                walk(&path)
            } else {
                vec![path]
            }
        })
        .collect()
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
