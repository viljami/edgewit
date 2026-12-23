use std::fs;

use tempfile::TempDir;

use super::*;
use crate::{snapshot::store::FsStore, store::CommitPoint};

/// A commit of the files `one` (three bytes) and `large` (a little over two parts).
struct Two(Vec<u8>);

impl crate::remote::Commit for Two {
    fn point(&self) -> io::Result<CommitPoint> {
        Ok(CommitPoint {
            seq_no: 4,
            meta: "the meta".to_owned(),
            files: vec![
                ("one".to_owned(), 3),
                ("large".to_owned(), self.0.len() as u64),
            ],
        })
    }

    fn read(&self, name: &str, offset: u64, len: u64) -> io::Result<Vec<u8>> {
        let bytes = if name == "one" { b"one" } else { &self.0[..] };
        let start = usize::try_from(offset).unwrap();
        let end = start + usize::try_from(len).unwrap();
        Ok(bytes[start..end.min(bytes.len())].to_vec())
    }
}

fn large() -> Vec<u8> {
    (0..2 * PART + 5)
        .map(|n| u8::try_from(n % 251).unwrap())
        .collect()
}

fn directory(dir: &TempDir) -> Remote {
    let store = Arc::new(FsStore::new(&dir.path().join("repo")));
    let segments = Segments::new(store, "u", 0);
    segments.add_first(&Two(large())).unwrap();
    let commit = segments.latest().unwrap().unwrap();
    let cache = Cache::open(&dir.path().join("cache"), u64::MAX).unwrap();
    Remote::new(segments, commit, Arc::new(cache))
}

#[test]
fn a_file_reads_as_it_was_uploaded_whatever_the_range() {
    let dir = TempDir::new().unwrap();
    let remote = directory(&dir);
    assert_eq!(remote.size(), 3 + 2 * PART + 5);
    let large = large();
    let part = usize::try_from(PART).unwrap();
    let file = remote.get_file_handle(Path::new("large")).unwrap();
    assert_eq!(file.len(), large.len());
    for range in [
        0..0,
        0..4,
        part - 1..part,
        part..part + 1,
        part - 2..part + 2,
        10..2 * part + 3,
        2 * part..large.len(),
        0..large.len(),
    ] {
        let bytes = file.read_bytes(range.clone()).unwrap();
        assert!(*bytes == large[range.clone()], "{range:?}");
    }
}

#[test]
fn only_the_parts_a_range_touches_are_read() {
    let dir = TempDir::new().unwrap();
    let remote = directory(&dir);
    let file = remote.get_file_handle(Path::new("large")).unwrap();
    file.read_bytes(0..0).unwrap();
    assert_eq!(remote.cache.stats().misses, 0);
    let start = usize::try_from(2 * PART).unwrap();
    file.read_bytes(start..start + 1).unwrap();
    assert_eq!(remote.cache.stats().used, 5);
    file.read_bytes(start - 1..start).unwrap();
    assert_eq!(remote.cache.stats().used, 5 + PART);
}

#[test]
fn it_holds_the_commits_files_and_no_other() {
    let dir = TempDir::new().unwrap();
    let remote = directory(&dir);
    for (name, here) in [("one", true), ("meta.json", true), ("other", false)] {
        assert_eq!(remote.exists(Path::new(name)).unwrap(), here, "{name}");
    }
    let meta = remote.atomic_read(Path::new("meta.json")).unwrap();
    assert_eq!(meta, b"the meta");
    let missing = remote.atomic_read(Path::new(".managed.json"));
    assert!(matches!(missing, Err(OpenReadError::FileDoesNotExist(_))));
    let missing = remote.get_file_handle(Path::new("other"));
    assert!(matches!(missing, Err(OpenReadError::FileDoesNotExist(_))));
}

#[test]
fn it_takes_no_writes() {
    let dir = TempDir::new().unwrap();
    let remote = directory(&dir);
    let path = Path::new("one");
    assert!(remote.delete(path).is_err());
    assert!(remote.open_write(path).is_err());
    assert!(remote.atomic_write(path, b"x").is_err());
    let writer = Lock {
        filepath: "writer".into(),
        is_blocking: false,
    };
    assert!(remote.acquire_lock(&writer).is_err());
    let reader = Lock {
        is_blocking: true,
        ..writer
    };
    assert!(remote.acquire_lock(&reader).is_ok());
    assert!(remote.sync_directory().is_ok());
}

#[test]
fn a_repository_that_lost_a_file_is_an_error() {
    let dir = TempDir::new().unwrap();
    let remote = directory(&dir);
    fs::remove_dir_all(dir.path().join("repo/u")).unwrap();
    let file = remote.get_file_handle(Path::new("one")).unwrap();
    assert!(file.read_bytes(0..3).is_err());
}
