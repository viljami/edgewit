use std::{collections::BTreeMap, path::Path};

use tempfile::TempDir;

use super::*;
use crate::snapshot::store::FsStore;

/// A commit in memory: its `_seq_no` and files.
struct Fake(u64, BTreeMap<&'static str, Vec<u8>>);

impl Commit for Fake {
    fn point(&self) -> io::Result<CommitPoint> {
        Ok(CommitPoint {
            seq_no: self.0,
            meta: format!("{} {:?}", self.0, self.1.keys()),
            files: self
                .1
                .iter()
                .map(|(name, bytes)| ((*name).to_owned(), bytes.len() as u64))
                .collect(),
        })
    }

    fn read(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let (from, len) = (
            usize::try_from(offset).unwrap(),
            usize::try_from(len).unwrap(),
        );
        Ok(self.1[name][from..from + len].to_vec())
    }
}

fn commit<const N: usize>(seq_no: u64, files: [(&'static str, &[u8]); N]) -> Fake {
    let files = files.map(|(name, bytes)| (name, bytes.to_vec()));
    Fake(seq_no, BTreeMap::from(files))
}

fn segments(dir: &Path) -> Segments {
    Segments::new(Arc::new(FsStore::new(dir)), "uuid", 0)
}

/// The files of the newest commit and their bytes.
fn held(segments: &Segments) -> Vec<(String, Vec<u8>)> {
    let manifest = segments.latest().unwrap().unwrap();
    let bytes = |file: &File| {
        (0..)
            .map_while(|part| segments.read(file, part).unwrap())
            .flatten()
            .collect()
    };
    let files = manifest.files.iter();
    files.map(|file| (file.name.clone(), bytes(file))).collect()
}

#[test]
fn a_commit_uploads_only_the_files_the_repository_lacks() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    assert_eq!(segments.latest().unwrap(), None);

    let first = commit(3, [("a", b"one")]);
    let (_, sent) = segments.upload(&first, 1).unwrap();
    assert_eq!(sent, Some(Sent { files: 1, bytes: 3 }));
    assert_eq!(segments.upload(&first, 1).unwrap().1, None);

    let second = commit(5, [("a", b"one"), ("b", b"three")]);
    let (_, sent) = segments.upload(&second, 1).unwrap();
    assert_eq!(sent, Some(Sent { files: 1, bytes: 5 }));
    assert_eq!(segments.latest().unwrap().unwrap().seq_no, 5);
    assert_eq!(
        held(&segments),
        [
            ("a".to_owned(), b"one".to_vec()),
            ("b".to_owned(), b"three".to_vec())
        ]
    );
}

/// The next primary may give other deletes the name that the last one gave its own.
#[test]
fn deletes_are_uploaded_again_by_another_primary() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    let commit = |seq_no, deletes| commit(seq_no, [("a.4.del", deletes), ("a.idx", b"one")]);
    segments.upload(&commit(4, b"first"), 1).unwrap();
    let (_, sent) = segments.upload(&commit(5, b"first"), 1).unwrap();
    assert_eq!(sent, Some(Sent::default()));

    let (_, sent) = segments.upload(&commit(5, b"other"), 2).unwrap();
    assert_eq!(sent, Some(Sent { files: 1, bytes: 5 }));
    assert_eq!(held(&segments)[0].1, b"other");
}

#[test]
fn a_large_file_goes_in_parts() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    let part = usize::try_from(PART).unwrap();
    let mut large = vec![1; part];
    large.extend([2; 10]);
    let whole = vec![3; part];
    segments
        .upload(
            &commit(1, [("empty", b""), ("large", &large), ("whole", &whole)]),
            1,
        )
        .unwrap();
    let held = held(&segments);
    assert!(held[0].1.is_empty());
    assert!(held[1].1 == large && held[2].1 == whole);
    let data = dir.path().join("uuid/0/segments/data");
    assert_eq!(std::fs::read_dir(data.join("1-large")).unwrap().count(), 2);
    assert_eq!(std::fs::read_dir(data.join("1-whole")).unwrap().count(), 1);
}

#[test]
fn a_primary_whose_term_is_over_uploads_nothing() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    segments.upload(&commit(9, [("a", b"old")]), 1).unwrap();
    // The new primary wrote less, and still wins; it does not send again what is there.
    let sent = segments.upload(&commit(4, [("a", b"old"), ("b", b"new")]), 2);
    assert_eq!(sent.unwrap().1, Some(Sent { files: 1, bytes: 3 }));
    let refused = segments
        .upload(&commit(12, [("c", b"late")]), 1)
        .unwrap_err();
    assert_eq!(
        refused.to_string(),
        "primary term [1] is over: the repository holds a commit of [2]"
    );
    let latest = segments.latest().unwrap().unwrap();
    assert_eq!((latest.term, latest.seq_no), (2, 4));
    assert_eq!(held(&segments).len(), 2);
}

#[test]
fn a_file_goes_a_while_after_the_last_commit_that_named_it() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    let (start, second) = (SystemTime::now(), Duration::from_secs(1));
    let upload = |commit: &Fake, term, at| segments.upload_at(commit, term, at).unwrap().1;
    let here = |file: &str| dir.path().join("uuid/0/segments/data").join(file).exists();
    // What an upload that failed left.
    let store = FsStore::new(dir.path());
    store.write("uuid/0/segments/data/1-x/0", b"x").unwrap();

    upload(&commit(1, [("a", b"1"), ("b", b"2")]), 1, start);
    // Uploaded long ago, dropped just now.
    let dropped = start + GRACE * 2;
    upload(&commit(2, [("b", b"2")]), 1, dropped);
    assert_eq!(segments.commits().unwrap(), [(1, 2)]);
    upload(
        &commit(3, [("b", b"2"), ("c", b"3")]),
        1,
        dropped + GRACE - second,
    );
    assert!(here("1-a/0") && here("1-x/0"));

    upload(&commit(4, [("b", b"2"), ("d", b"4")]), 1, dropped + GRACE);
    assert!(!here("1-a/0") && !here("1-x/0"));
    assert!(here("1-c/0"), "dropped just now");
    // A new primary that still has a dropped file names it again, and it stays.
    let sent = upload(
        &commit(4, [("b", b"2"), ("c", b"3")]),
        2,
        dropped + GRACE + second,
    );
    assert_eq!(sent, Some(Sent::default()));
    upload(&commit(5, [("c", b"3")]), 2, dropped + GRACE * 3);
    assert_eq!(held(&segments), [("c".to_owned(), b"3".to_vec())]);
}

#[test]
fn a_primary_that_was_replaced_removes_nothing() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    segments.upload(&commit(1, [("a", b"1")]), 1).unwrap();
    let old = segments.latest().unwrap().unwrap();
    segments
        .upload(&commit(1, [("a", b"1"), ("b", b"2")]), 2)
        .unwrap();
    segments
        .clean(&old, true, SystemTime::now() + GRACE * 2)
        .unwrap();
    assert_eq!(held(&segments).len(), 2);
}

#[test]
fn a_missing_or_short_part_is_an_error() {
    let dir = TempDir::new().unwrap();
    let segments = segments(dir.path());
    segments.upload(&commit(1, [("a", b"123")]), 1).unwrap();
    let file = segments.latest().unwrap().unwrap().files.remove(0);
    let part = dir.path().join("uuid/0/segments/data/1-a/0");
    std::fs::write(&part, b"12").unwrap();
    assert!(segments.read(&file, 0).is_err());
    std::fs::remove_file(&part).unwrap();
    assert!(segments.read(&file, 0).is_err());
}
