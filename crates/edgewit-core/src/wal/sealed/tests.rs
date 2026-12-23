use std::{fs, path::PathBuf};

use rstest::rstest;

use super::*;
use crate::{
    vault::tests::{master, unlocked},
    wal::{Op, Wal, has_records, segment_path},
};

fn record(seq_no: u64) -> Record {
    Record {
        seq_no,
        op: Op::Index,
        id: format!("id-{seq_no}"),
        version: 1,
        source: Some(r#"{"secret":1}"#.to_owned()),
        routing: None,
    }
}

fn seq_nos(records: &[Record]) -> Vec<u64> {
    records.iter().map(|record| record.seq_no).collect()
}

/// The log in `dir` with one append for each of `appends`, which are the numbers of its records.
fn write(dir: &Path, appends: &[&[u64]]) -> PathBuf {
    let (mut wal, _) = Wal::open(dir).unwrap();
    for append in appends {
        let records: Vec<Record> = append.iter().copied().map(record).collect();
        wal.append(&records).unwrap();
    }
    let path = segment_path(dir, wal.generation);
    assert_eq!(wal.total_bytes(), fs::metadata(&path).unwrap().len());
    path
}

/// Where each frame of the segment `bytes` starts.
fn frames(bytes: &[u8]) -> Vec<usize> {
    let mut starts = Vec::new();
    let mut at = HEADER;
    while let Some((_, sealed)) = framed(&bytes[at..]) {
        starts.push(at);
        at += FRAME + sealed.len();
    }
    assert_eq!(at, bytes.len());
    starts
}

#[test]
fn appended_records_are_read_back_and_never_shown() {
    let dir = unlocked();

    let path = write(dir.path(), &[&[0], &[1, 2]]);

    let bytes = fs::read(path).unwrap();
    for text in ["secret", "id-1", "first"] {
        assert!(
            !bytes
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        );
    }
    assert_eq!(frames(&bytes).len(), 2);
    let (_, found) = Wal::open(dir.path()).unwrap();
    assert_eq!(found, [record(0), record(1), record(2)]);
}

#[test]
fn a_new_segment_holds_nothing_until_the_first_append() {
    let dir = unlocked();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    assert!(!has_records(dir.path()).unwrap());
    wal.append(&[record(0)]).unwrap();
    assert!(has_records(dir.path()).unwrap());
    wal.truncate().unwrap();
    assert!(!has_records(dir.path()).unwrap());
    wal.append(&[record(1)]).unwrap();
    drop(wal);
    assert_eq!(seq_nos(&Wal::open(dir.path()).unwrap().1), [1]);
}

#[test]
fn records_kept_from_older_segments_are_encrypted_and_go_on() {
    let dir = unlocked();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    wal.append(&[record(0), record(1)]).unwrap();

    wal.keep_only(&[record(1)]).unwrap();
    wal.append(&[record(2)]).unwrap();

    let bytes = fs::read(segment_path(dir.path(), wal.generation)).unwrap();
    assert_eq!(wal.total_bytes(), bytes.len() as u64);
    let counters: Vec<u64> = frames(&bytes)
        .into_iter()
        .map(|at| framed(&bytes[at..]).unwrap().0)
        .collect();
    assert_eq!(counters, [0, 1]);
    assert_eq!(seq_nos(&Wal::open(dir.path()).unwrap().1), [1, 2]);
}

/// What was written of a failed append may still be on the disk, encrypted with its nonce.
#[test]
fn a_failed_append_uses_its_nonce_up() {
    let dir = unlocked();
    let (mut wal, _) = Wal::open(dir.path()).unwrap();
    let path = segment_path(dir.path(), wal.generation);
    let writable = std::mem::replace(&mut wal.file, fs::File::open(&path).unwrap());
    wal.append(&[record(0)]).unwrap_err();
    wal.file = writable;

    wal.append(&[record(1)]).unwrap();

    let bytes = fs::read(&path).unwrap();
    assert_eq!(framed(&bytes[HEADER..]).unwrap().0, 1);
    drop(wal);
    assert_eq!(seq_nos(&Wal::open(dir.path()).unwrap().1), [1]);
}

#[rstest]
#[case::in_the_last_frame(3)]
#[case::in_its_start(70)]
fn a_torn_append_is_cut_off_whole(#[case] cut: u64) {
    let dir = unlocked();
    let path = write(dir.path(), &[&[0], &[1, 2]]);
    let bytes = fs::read(&path).unwrap();
    let last = frames(&bytes)[1] as u64;
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_len(if cut == 3 {
        bytes.len() as u64 - 3
    } else {
        last + 7
    })
    .unwrap();

    let (wal, found) = Wal::open(dir.path()).unwrap();

    assert_eq!(seq_nos(&found), [0]);
    assert_eq!(fs::metadata(&path).unwrap().len(), last);
    assert_eq!(wal.total_bytes(), last);
}

#[test]
fn a_segment_cut_inside_its_header_holds_nothing() {
    let dir = unlocked();
    let path = write(dir.path(), &[&[0]]);
    for len in [HEADER as u64 - 1, 3] {
        let file = fs::File::options().write(true).open(&path).unwrap();
        file.set_len(len).unwrap();
        let (_, found) = Wal::open(dir.path()).unwrap();
        assert_eq!(found, []);
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::write(&path, b"EDGEWIT\x01 and more").unwrap();
    }
}

/// The offsets are into the first of two frames, or into the header.
#[rstest]
#[case::mark(HEADER, 48)]
#[case::length(HEADER + 4, 48)]
#[case::counter(HEADER + 8, 48)]
#[case::records(HEADER + 30, 48)]
#[case::salt(20, 48)]
#[case::start(0, 0)]
fn damage_before_an_acknowledged_append_is_an_error(#[case] at: usize, #[case] damaged: usize) {
    let dir = unlocked();
    let path = write(dir.path(), &[&[0], &[1]]);
    let mut bytes = fs::read(&path).unwrap();
    let later = frames(&bytes)[1];
    bytes[at] ^= 1;
    fs::write(&path, &bytes).unwrap();

    let err = Wal::open(dir.path()).unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::InvalidData);
    let text = err.to_string();
    let place = format!("is damaged at offset {damaged}, before");
    assert!(text.contains(&place), "{text}");
    // Damage of the salt leaves the first frame looking whole, but it is not behind the damage.
    assert!(
        text.contains(&format!("writes at offset {later}.")),
        "{text}"
    );
    assert_eq!(fs::read(&path).unwrap(), bytes);
}

/// A power cut can keep a later part of the only append without its start: it was never acknowledged.
#[rstest]
fn a_damaged_only_append_ends_the_log(#[values(0, 20, HEADER, HEADER + 30)] at: usize) {
    let dir = unlocked();
    let path = write(dir.path(), &[&[0]]);
    let mut bytes = fs::read(&path).unwrap();
    bytes[at] ^= 1;
    fs::write(&path, &bytes).unwrap();
    for _ in 0..2 {
        assert_eq!(Wal::open(dir.path()).unwrap().1, []);
    }
}

#[test]
fn a_plain_segment_is_read_after_it_was_encrypted_whole() {
    let dir = tempfile::tempdir().unwrap();
    let log = dir.path().join("indices");
    fs::create_dir(&log).unwrap();
    let path = write(&log, &[&[0], &[1, 2]]);
    let len = fs::metadata(&path).unwrap().len();
    let file = fs::File::options().write(true).open(&path).unwrap();
    file.set_len(len - 3).unwrap();

    vault::unlock(dir.path(), &master(7), &[]).unwrap();

    let sealed = fs::read(&path).unwrap();
    for _ in 0..2 {
        let (wal, found) = Wal::open(&log).unwrap();
        assert_eq!(seq_nos(&found), [0, 1]);
        assert_eq!(wal.total_bytes(), sealed.len() as u64);
        assert_eq!(fs::read(&path).unwrap(), sealed);
    }
}

#[test]
fn a_segment_that_cannot_be_opened_is_named() {
    let (dir, other) = (unlocked(), tempfile::tempdir().unwrap());
    let path = write(dir.path(), &[&[0]]);
    let copy = other.path().join(path.file_name().unwrap());
    fs::copy(&path, &copy).unwrap();
    let err = Wal::open(other.path()).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "{}: the file is encrypted: set encryption.key_file",
            copy.display()
        )
    );
}

/// When encryption is turned off (ADR 0160).
#[test]
fn a_segment_becomes_plain_without_its_torn_tail() {
    let (dir, plain) = (unlocked(), tempfile::tempdir().unwrap());
    let path = write(dir.path(), &[&[0], &[1, 2]]);
    let vault = vault::of(&path).unwrap();
    let whole = fs::read(&path).unwrap();
    let header = Header::read(&whole).unwrap().unwrap();
    let torn = &whole[..frames(&whole)[1] + 20];
    for (bytes, kept) in [(whole.as_slice(), vec![0, 1, 2]), (torn, vec![0])] {
        let opened = unseal(&path, &vault, &header, bytes).unwrap();
        fs::write(plain.path().join(path.file_name().unwrap()), opened).unwrap();
        assert_eq!(seq_nos(&Wal::open(plain.path()).unwrap().1), kept);
    }
    let mut damaged = whole.clone();
    damaged[HEADER + 30] ^= 1;
    let err = unseal(&path, &vault, &header, &damaged).unwrap_err();
    assert!(err.to_string().contains("is damaged at offset"), "{err}");
}
