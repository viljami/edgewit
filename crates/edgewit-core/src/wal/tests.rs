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
    let torn = encode(&[record(1, Op::Index, Some("{}"))]).unwrap();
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

/// `wal` with a segment that refuses writes, as a full disk does, while `f` runs; then `torn` is at its end, as what a
/// full disk took of the record.
fn on_a_full_disk(wal: &mut Wal, torn: &[u8], f: impl FnOnce(&mut Wal)) {
    let path = segment_path(&wal.dir, wal.generation);
    let read_only = File::open(&path).unwrap();
    let file = std::mem::replace(&mut wal.file, read_only);
    f(wal);
    wal.file = file;
    let mut segment = OpenOptions::new().append(true).open(path).unwrap();
    segment.write_all(torn).unwrap();
}

#[test]
fn records_after_a_failed_append_survive_a_reopen() {
    let dir = tempfile::tempdir().unwrap();
    let kept = [
        record(0, Op::Index, Some("{}")),
        record(1, Op::Index, Some(r#"{"after":true}"#)),
    ];
    let mut torn = encode(&[record(1, Op::Index, Some(r#"{"full":true}"#))]).unwrap();
    torn.truncate(torn.len() / 2);
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&kept[..1]).unwrap();

    on_a_full_disk(&mut wal, &torn, |wal| {
        wal.append(&[record(1, Op::Index, Some(r#"{"full":true}"#))])
            .unwrap_err();
    });
    wal.append(&kept[1..]).unwrap();
    let total = wal.total_bytes();
    drop(wal);

    let (wal, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, kept);
    assert_eq!(wal.total_bytes(), total);
}

/// Reading stops at a torn record, so a record behind one would be lost: it is refused instead.
#[test]
fn nothing_is_appended_behind_a_torn_record_that_cannot_be_cut_off() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    on_a_full_disk(&mut wal, b"torn", |wal| {
        for _ in 0..2 {
            wal.append(&[record(0, Op::Index, Some("{}"))]).unwrap_err();
        }
        assert!(wal.torn);
    });
}

#[test]
fn truncate_leaves_a_failed_append_behind() {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(0, Op::Index, Some("{}"))]).unwrap();
    on_a_full_disk(&mut wal, b"torn", |wal| {
        wal.append(&[record(1, Op::Index, Some("{}"))]).unwrap_err();
    });
    wal.truncate().unwrap();
    let after = [
        record(2, Op::Index, Some("{}")),
        record(3, Op::Delete, None),
    ];
    wal.append(&after[..1]).unwrap();
    wal.append(&after[1..]).unwrap();
    drop(wal);

    assert_eq!(Wal::open(dir.path()).unwrap().1, after);
}

#[test]
fn a_new_segment_holds_the_records_to_keep_and_takes_more() {
    let dir = tempfile::tempdir().unwrap();
    let written: Vec<Record> = (0..4)
        .map(|seq_no| record(seq_no, Op::Index, Some("{}")))
        .collect();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&written[..3]).unwrap();

    wal.keep_only(&written[2..3]).unwrap();
    wal.append(&written[3..]).unwrap();
    let total = wal.total_bytes();
    drop(wal);

    let segment = segment_path(dir.path(), 1);
    assert_eq!(segments(dir.path()), [1]);
    assert_eq!(fs::metadata(segment).unwrap().len(), total);
    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, written[2..]);
}

/// As on a full disk: a directory in the way of the new segment's file keeps it from being written.
#[test]
fn records_stay_when_the_segment_to_keep_them_in_cannot_be_written() {
    let dir = tempfile::tempdir().unwrap();
    let written: Vec<Record> = (0..3)
        .map(|seq_no| record(seq_no, Op::Index, Some("{}")))
        .collect();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&written[..2]).unwrap();
    fs::create_dir(dir.path().join(format!("{}.tmp", segment_name(1)))).unwrap();

    let err = wal.keep_only(&written[1..2]).unwrap_err();
    assert_eq!(err.kind(), io::ErrorKind::IsADirectory);
    wal.append(&written[2..]).unwrap();
    drop(wal);

    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, written);
}

/// A segment of `appends`, each of so many records, with the byte `damage` past the start of record `damaged` flipped.
/// Returns what opening it finds.
fn reopened_after_damage(
    appends: &[u64],
    damaged: usize,
    damage: usize,
) -> (tempfile::TempDir, io::Result<Vec<u64>>) {
    let dir = tempfile::tempdir().unwrap();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    let mut next = 0;
    for count in appends {
        // A document that quotes a record's start is not taken for one.
        let source = r#"{"text":"{\"first\":true,"}"#;
        let records: Vec<Record> = (next..next + count)
            .map(|seq_no| record(seq_no, Op::Index, Some(source)))
            .collect();
        wal.append(&records).unwrap();
        next += count;
    }
    drop(wal);
    let path = segment_path(dir.path(), 0);
    let mut bytes = fs::read(&path).unwrap();
    let mut start = 0;
    for _ in 0..damaged {
        start += decode(&bytes[start..]).unwrap().unwrap().1;
    }
    bytes[start + damage] ^= 1;
    fs::write(&path, bytes).unwrap();
    let found = Wal::open(dir.path())
        .map(|(_, records)| records.iter().map(|record| record.seq_no).collect());
    (dir, found)
}

/// The byte 0 is the record's length, 4 its checksum and 20 its payload.
#[rstest::rstest]
fn a_damaged_record_before_acknowledged_ones_is_an_error(
    #[values(0, 1, 2)] damaged: usize,
    #[values(0, 4, 20)] damage: usize,
) {
    let (dir, found) = reopened_after_damage(&[1, 2, 2], damaged, damage);

    let err = found.unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    let path = segment_path(dir.path(), 0);
    let start = format!(
        "the write-ahead log {} is damaged at offset ",
        path.display()
    );
    assert!(err.to_string().starts_with(&start), "{err}");
    Wal::open(dir.path()).expect_err("the file is left as it is");
}

/// A power cut during an append can keep a later part of it without an earlier one: none of it was acknowledged.
#[rstest::rstest]
fn a_damaged_record_of_the_last_append_ends_the_log(
    #[values(3, 4)] damaged: usize,
    #[values(0, 4, 20)] damage: usize,
) {
    let (_dir, found) = reopened_after_damage(&[1, 2, 2], damaged, damage);

    let kept: Vec<u64> = (0..damaged as u64).collect();
    assert_eq!(found.unwrap(), kept);
}
