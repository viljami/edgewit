use std::{path::Path, time::Duration};

use super::{DIR, Freed, collect_garbage, read, write};
use crate::{
    snapshot::layout,
    wal::{Op, Record},
};

fn record(seq_no: u64) -> Record {
    Record {
        seq_no,
        op: Op::Index,
        id: format!("doc-{seq_no}"),
        version: 1,
        source: Some(format!(
            r#"{{"n":{seq_no},"text":"some words to fill the line"}}"#
        )),
    }
}

fn records(range: std::ops::Range<u64>) -> Vec<Record> {
    range.map(record).collect()
}

fn blob_count(location: &Path) -> usize {
    std::fs::read_dir(location.join(DIR)).map_or(0, Iterator::count)
}

#[test]
fn chunks_read_back_as_the_records_written() {
    let location = tempfile::tempdir().unwrap();
    let written = records(0..5000);
    let ids = write(location.path(), &written).unwrap();
    assert!(ids.len() > 1, "five thousand documents span several chunks");
    assert_eq!(read(location.path(), &ids).unwrap(), written);
}

#[test]
fn a_second_snapshot_after_a_small_change_writes_only_the_changed_chunks() {
    let location = tempfile::tempdir().unwrap();
    let first = write(location.path(), &records(0..20_000)).unwrap();
    let before = blob_count(location.path());
    // One document deleted in the middle, one added at the end.
    let mut changed = records(0..20_000);
    changed.remove(10_000);
    changed.push(record(20_000));
    let second = write(location.path(), &changed).unwrap();
    let new = blob_count(location.path()) - before;
    assert!(new <= 3, "{new} new chunks of {}", second.len());
    let shared = second.iter().filter(|id| first.contains(id)).count();
    assert!(
        shared + 3 >= second.len(),
        "{shared} of {} shared",
        second.len()
    );
    assert_eq!(read(location.path(), &second).unwrap(), changed);
}

#[test]
fn deleting_a_snapshot_removes_only_chunks_no_other_lists() {
    let location = tempfile::tempdir().unwrap();
    let path = location.path();
    layout::write_shard(path, "one", "logs", 0, &records(0..3000)).unwrap();
    layout::write_shard(path, "two", "logs", 0, &records(0..4000)).unwrap();
    let both = blob_count(path);
    // Every chunk is fresh: within the grace period nothing is removed.
    assert_eq!(
        collect_garbage(path, Duration::from_secs(3600)).unwrap(),
        Freed::default()
    );
    std::fs::remove_dir_all(path.join("two")).unwrap();
    let freed = collect_garbage(path, Duration::ZERO).unwrap();
    assert!(freed.blobs >= 1 && freed.bytes > 0, "{freed:?}");
    assert_eq!(
        blob_count(path),
        both - usize::try_from(freed.blobs).unwrap()
    );
    assert_eq!(
        layout::read_shard(path, "one", "logs", 0).unwrap(),
        records(0..3000)
    );
}

#[test]
fn an_older_snapshot_s_shard_file_is_still_read() {
    let location = tempfile::tempdir().unwrap();
    let dir = location.path().join("old/indices/logs");
    std::fs::create_dir_all(&dir).unwrap();
    let lines: String = records(0..3)
        .iter()
        .map(|record| serde_json::to_string(record).unwrap() + "\n")
        .collect();
    std::fs::write(dir.join("0.json"), lines).unwrap();
    assert!(layout::has_shard(location.path(), "old", "logs", 0));
    assert_eq!(
        layout::read_shard(location.path(), "old", "logs", 0).unwrap(),
        records(0..3)
    );
}

#[test]
fn a_chunk_id_that_is_not_a_hash_is_refused() {
    let location = tempfile::tempdir().unwrap();
    let error = read(location.path(), &["../../etc/passwd".to_owned()]).unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}
