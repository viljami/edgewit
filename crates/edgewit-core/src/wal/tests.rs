use std::fs;

use super::*;

fn record(seq_no: u64, op: Op, source: Option<&str>) -> Record {
    Record {
        seq_no,
        op,
        id: format!("id-{seq_no}"),
        version: 1,
        source: source.map(str::to_owned),
        routing: None,
    }
}

fn segments(dir: &Path) -> Vec<u64> {
    generations(dir).unwrap()
}

#[test]
fn appended_records_are_read_back_in_order_after_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let written = vec![
        record(0, Op::Index, Some(r#"{"a":1}"#)),
        record(1, Op::Delete, None),
        record(2, Op::Index, Some(r#"{"b":"x"}"#)),
    ];
    let (mut wal, found) = Wal::open(dir.path()).unwrap();
    assert!(found.is_empty());
    wal.append(&written[..1]).unwrap();
    wal.append(&written[1..]).unwrap();
    drop(wal);

    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, written);
}

#[test]
fn every_open_starts_a_new_segment() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(0, Op::Index, Some("{}"))]).unwrap();
    drop(wal);
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(1, Op::Index, Some("{}"))]).unwrap();
    drop(wal);

    assert_eq!(segments(dir.path()), [0, 1]);
    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found.iter().map(|r| r.seq_no).collect::<Vec<_>>(), [0, 1]);
}

#[test]
fn a_torn_tail_is_discarded_and_the_segment_truncated() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(0, Op::Index, Some("{}"))]).unwrap();
    let kept = wal.total_bytes();
    drop(wal);
    let path = segment_path(dir.path(), 0);
    let mut torn = Vec::new();
    encode(&record(1, Op::Index, Some("{}")), &mut torn).unwrap();
    let mut file = OpenOptions::new().append(true).open(&path).unwrap();
    file.write_all(&torn[..torn.len() - 3]).unwrap();
    drop(file);

    let (wal, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, [record(0, Op::Index, Some("{}"))]);
    assert_eq!(fs::metadata(&path).unwrap().len(), kept);
    assert_eq!(wal.total_bytes(), kept);
}

#[test]
fn a_record_with_a_wrong_crc_ends_the_segment() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[
        record(0, Op::Index, Some("{}")),
        record(1, Op::Index, Some(r#"{"x":1}"#)),
        record(2, Op::Index, Some("{}")),
    ])
    .unwrap();
    drop(wal);
    let path = segment_path(dir.path(), 0);
    let mut bytes = fs::read(&path).unwrap();
    let second = HEADER + u32_le(&bytes[..4]) as usize;
    bytes[second + HEADER + 2] ^= 0xff;
    fs::write(&path, &bytes).unwrap();

    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, [record(0, Op::Index, Some("{}"))]);
    assert_eq!(
        fs::metadata(&path).unwrap().len(),
        u64::try_from(second).unwrap()
    );
}

#[test]
fn a_header_alone_is_a_torn_tail() {
    let dir = tempfile::tempdir().unwrap();
    let (wal, _) = Wal::open(dir.path()).unwrap();
    drop(wal);
    fs::write(segment_path(dir.path(), 0), [1, 0, 0]).unwrap();

    let (_, found) = Wal::open(dir.path()).unwrap();
    assert!(found.is_empty());
    assert_eq!(fs::metadata(segment_path(dir.path(), 0)).unwrap().len(), 0);
}

#[test]
fn truncate_deletes_every_older_segment() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(0, Op::Index, Some("{}"))]).unwrap();
    drop(wal);
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(1, Op::Index, Some("{}"))]).unwrap();

    wal.truncate().unwrap();
    assert_eq!(wal.total_bytes(), 0);
    assert_eq!(segments(dir.path()), [2]);
    wal.append(&[record(2, Op::Delete, None)]).unwrap();
    drop(wal);

    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, [record(2, Op::Delete, None)]);
}

#[test]
fn files_that_are_not_segments_are_ignored() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("notes.txt"), "x").unwrap();
    fs::write(dir.path().join("x.wal"), "x").unwrap();
    let (_, found) = Wal::open(dir.path()).unwrap();
    assert!(found.is_empty());
    assert_eq!(segments(dir.path()), [0]);
}

#[test]
fn has_records_reports_any_non_empty_segment() {
    let dir = tempfile::tempdir().unwrap();
    let wal_dir = dir.path().join("wal");
    assert!(!has_records(&wal_dir).unwrap(), "missing directory");
    let (mut wal, _) = Wal::open(&wal_dir).unwrap();
    assert!(!has_records(&wal_dir).unwrap(), "empty segment");
    wal.append(&[record(0, Op::Delete, None)]).unwrap();
    assert!(has_records(&wal_dir).unwrap());
    wal.truncate().unwrap();
    assert!(!has_records(&wal_dir).unwrap(), "truncated");
}
