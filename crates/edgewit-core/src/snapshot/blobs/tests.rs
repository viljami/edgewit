use std::{path::Path, time::Duration};

use super::{DIR, Files, Freed, List, collect_garbage, read, write};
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
        routing: None,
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
    let list = write(
        &crate::snapshot::store::FsStore::new(location.path()),
        written.iter().cloned().map(Ok),
    )
    .unwrap();
    let ids = list.blobs();
    assert!(ids.len() > 1, "five thousand documents span several chunks");
    assert_eq!(
        read(&crate::snapshot::store::FsStore::new(location.path()), ids).unwrap(),
        written
    );
    let List::Described {
        incremental, total, ..
    } = list
    else {
        panic!("{list:?}");
    };
    assert_eq!(incremental, total, "every chunk is new");
    assert_eq!(
        total,
        super::total(&crate::snapshot::store::FsStore::new(location.path()), ids).unwrap()
    );
}

#[test]
fn a_second_snapshot_after_a_small_change_writes_only_the_changed_chunks() {
    let location = tempfile::tempdir().unwrap();
    let first = write(
        &crate::snapshot::store::FsStore::new(location.path()),
        records(0..20_000).into_iter().map(Ok),
    )
    .unwrap();
    let first = first.blobs();
    let before = blob_count(location.path());
    // One document deleted in the middle, one added at the end.
    let mut changed = records(0..20_000);
    changed.remove(10_000);
    changed.push(record(20_000));
    let second = write(
        &crate::snapshot::store::FsStore::new(location.path()),
        changed.iter().cloned().map(Ok),
    )
    .unwrap();
    let List::Described { incremental, .. } = &second else {
        panic!("{second:?}");
    };
    let new = blob_count(location.path()) - before;
    assert_eq!(incremental.file_count, u64::try_from(new).unwrap());
    let second = second.blobs();
    assert!(new <= 3, "{new} new chunks of {}", second.len());
    let shared = second.iter().filter(|id| first.contains(id)).count();
    assert!(
        shared + 3 >= second.len(),
        "{shared} of {} shared",
        second.len()
    );
    assert_eq!(
        read(
            &crate::snapshot::store::FsStore::new(location.path()),
            second
        )
        .unwrap(),
        changed
    );
}

#[test]
fn deleting_a_snapshot_removes_only_chunks_no_other_lists() {
    let location = tempfile::tempdir().unwrap();
    let path = location.path();
    layout::write_shard(
        &crate::snapshot::store::FsStore::new(path),
        "one",
        "logs",
        0,
        records(0..3000).into_iter().map(Ok),
    )
    .unwrap();
    layout::write_shard(
        &crate::snapshot::store::FsStore::new(path),
        "two",
        "logs",
        0,
        records(0..4000).into_iter().map(Ok),
    )
    .unwrap();
    let both = blob_count(path);
    // Every chunk is fresh: within the grace period nothing is removed.
    assert_eq!(
        collect_garbage(
            &crate::snapshot::store::FsStore::new(path),
            Duration::from_secs(3600)
        )
        .unwrap(),
        Freed::default()
    );
    std::fs::remove_dir_all(path.join("two")).unwrap();
    let cut_short = path.join(DIR).join("0123.json.abcdefgh.tmp");
    std::fs::write(&cut_short, b"[").unwrap();
    let both = both + 1;
    let freed =
        collect_garbage(&crate::snapshot::store::FsStore::new(path), Duration::ZERO).unwrap();
    assert!(freed.blobs >= 1 && freed.bytes > 0, "{freed:?}");
    assert!(!cut_short.exists());
    assert_eq!(
        blob_count(path),
        both - usize::try_from(freed.blobs).unwrap()
    );
    assert_eq!(
        layout::read_shard(
            &crate::snapshot::store::FsStore::new(path),
            "one",
            "logs",
            0
        )
        .unwrap(),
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
    assert!(layout::has_shard(
        &crate::snapshot::store::FsStore::new(location.path()),
        "old",
        "logs",
        0
    ));
    assert_eq!(
        layout::read_shard(
            &crate::snapshot::store::FsStore::new(location.path()),
            "old",
            "logs",
            0
        )
        .unwrap(),
        records(0..3)
    );
}

#[test]
fn a_plain_list_of_3_24_0_still_parses() {
    let list: List = serde_json::from_str(r#"["ab", "cd"]"#).unwrap();
    assert_eq!(list.blobs(), ["ab", "cd"]);
    assert_eq!(Files::default().file_count, 0);
}

#[test]
fn a_chunk_id_that_is_not_a_hash_is_refused() {
    let location = tempfile::tempdir().unwrap();
    let error = read(
        &crate::snapshot::store::FsStore::new(location.path()),
        &["../../etc/passwd".to_owned()],
    )
    .unwrap_err();
    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData);
}

/// Cut at the end of a line, a chunk still parses: only its hash tells that documents are missing.
#[rstest::rstest]
#[case::cut(|text: &str| text[..=text[..text.len() - 1].rfind('\n').unwrap()].to_owned())]
#[case::changed(|text: &str| text.replacen("words", "w0rds", 1))]
#[case::empty(|_: &str| String::new())]
fn a_damaged_chunk_is_an_error_and_not_fewer_documents(#[case] damage: fn(&str) -> String) {
    let location = tempfile::tempdir().unwrap();
    let store = crate::snapshot::store::FsStore::new(location.path());
    let list = write(&store, records(0..5000).into_iter().map(Ok)).unwrap();
    let id = &list.blobs()[0];
    let file = location.path().join(DIR).join(format!("{id}.json"));
    let text = std::fs::read_to_string(&file).unwrap();
    std::fs::write(&file, damage(&text)).unwrap();

    let err = read(&store, list.blobs()).unwrap_err();

    assert_eq!(
        err.to_string(),
        format!("chunk {id} is damaged: its content does not match its hash")
    );
}

#[test]
fn a_new_snapshot_writes_a_cut_chunk_again_instead_of_sharing_it() {
    let location = tempfile::tempdir().unwrap();
    let store = crate::snapshot::store::FsStore::new(location.path());
    let written = records(0..5000);
    let list = write(&store, written.iter().cloned().map(Ok)).unwrap();
    let file = location
        .path()
        .join(DIR)
        .join(format!("{}.json", list.blobs()[0]));
    std::fs::write(&file, "").unwrap();

    let again = write(&store, written.iter().cloned().map(Ok)).unwrap();

    assert_eq!(read(&store, again.blobs()).unwrap(), written);
}
