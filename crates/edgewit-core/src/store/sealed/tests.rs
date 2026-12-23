use std::io::Write as _;

use rstest::rstest;

use super::*;
use crate::vault::tests::unlocked;

/// `len` bytes, no two chunks alike.
fn text(len: usize) -> Vec<u8> {
    (0..len).map(|at| u8::try_from(at % 251).unwrap()).collect()
}

fn write(directory: &dyn Directory, name: &str, content: &[u8]) {
    let mut out = directory.open_write(Path::new(name)).unwrap();
    out.write_all(content).unwrap();
    out.terminate().unwrap();
}

/// Twice, so once from the cache.
#[rstest]
#[case::start(0..10)]
#[case::inside_a_chunk(CHUNK + 5..CHUNK + 9)]
#[case::over_a_boundary(CHUNK - 3..CHUNK + 3)]
#[case::a_whole_chunk(CHUNK..2 * CHUNK)]
#[case::the_last_byte(2 * CHUNK + 6..2 * CHUNK + 7)]
#[case::everything(0..2 * CHUNK + 7)]
#[case::nothing(5..5)]
#[case::nothing_at_the_end(2 * CHUNK + 7..2 * CHUNK + 7)]
fn a_range_of_a_file_is_read(#[case] range: Range<usize>) {
    let dir = unlocked();
    let directory = open(dir.path()).unwrap();
    let content = text(2 * CHUNK + 7);
    write(directory.as_ref(), "a.store", &content);

    let file = directory.get_file_handle(Path::new("a.store")).unwrap();

    assert_eq!(file.len(), content.len());
    for _ in 0..2 {
        let read = file.read_bytes(range.clone()).unwrap();
        assert_eq!(read.as_slice(), &content[range.clone()]);
    }
}

#[test]
fn what_is_read_is_kept_decrypted() {
    let dir = unlocked();
    let directory = open(dir.path()).unwrap();
    write(directory.as_ref(), "a.store", &text(2 * CHUNK));
    let vault = vault::of(dir.path()).unwrap();
    let bytes = directory.atomic_read(Path::new("a.store"));
    assert_eq!(bytes.unwrap(), text(2 * CHUNK));
    let file = std::fs::read(dir.path().join("a.store")).unwrap();
    let part = (Header::read(&file).unwrap().unwrap().salt, 0, 0);
    assert!(vault.cache.get(&part).is_none());

    let handle = directory.get_file_handle(Path::new("a.store")).unwrap();
    handle.read_bytes(CHUNK - 1..CHUNK).unwrap();

    // Only the chunk that holds it.
    assert_eq!(vault.cache.get(&part).unwrap().as_slice(), text(CHUNK));
}

#[test]
fn a_file_replaced_whole_is_read_back() {
    let dir = unlocked();
    let directory = open(dir.path()).unwrap();
    let path = Path::new("meta.json");

    for content in [&b"{}"[..], b"{\"a\":1}"] {
        directory.atomic_write(path, content).unwrap();
        assert_eq!(directory.atomic_read(path).unwrap(), content);
        assert_ne!(std::fs::read(dir.path().join(path)).unwrap(), content);
    }
    assert!(directory.exists(path).unwrap());
    directory.delete(path).unwrap();
    assert!(!directory.exists(path).unwrap());
}

#[test]
fn a_plain_file_in_a_sealed_directory_is_not_taken_for_an_index_file() {
    let dir = unlocked();
    std::fs::write(dir.path().join("a.store"), text(100)).unwrap();
    let directory = open(dir.path()).unwrap();
    let err = directory.get_file_handle(Path::new("a.store")).unwrap_err();
    assert!(err.to_string().contains("not encrypted"), "{err}");
}

#[test]
fn a_directory_outside_a_vault_is_plain() {
    let dir = tempfile::tempdir().unwrap();
    let directory = open(dir.path()).unwrap();
    write(directory.as_ref(), "a.store", b"text");
    assert_eq!(std::fs::read(dir.path().join("a.store")).unwrap(), b"text");
}

#[test]
fn a_closed_file_shows_no_key() {
    let dir = unlocked();
    let directory = open(dir.path()).unwrap();
    write(directory.as_ref(), "a.store", b"text");
    let file = directory.get_file_handle(Path::new("a.store")).unwrap();
    let shown = format!("{file:?}");
    assert!(shown.starts_with("SealedFile { sealed: "), "{shown}");
    assert!(shown.ends_with(".. }"), "{shown}");
}

#[test]
fn whole_chunks_reach_the_disk_with_a_flush() {
    let dir = unlocked();
    let directory = open(dir.path()).unwrap();
    let mut out = directory.open_write(Path::new("a.store")).unwrap();
    out.write_all(&text(2 * CHUNK + 1)).unwrap();
    out.flush().unwrap();
    let written = std::fs::metadata(dir.path().join("a.store")).unwrap().len();
    assert_eq!(written, (HEADER + 2 * SEALED_CHUNK) as u64);
}
