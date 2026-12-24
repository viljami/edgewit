use std::io::Write as _;

use tantivy::directory::TerminatingWrite as _;
use tempfile::TempDir;

use super::*;

fn write(files: &Files, name: &str, bytes: &[u8]) {
    let mut file = files.open_write(Path::new(name)).unwrap();
    file.write_all(bytes).unwrap();
    file.terminate().unwrap();
}

fn read(files: &Files, name: &str) -> Vec<u8> {
    let file = files.open_read(Path::new(name)).unwrap();
    file.read_bytes().unwrap().to_vec()
}

#[test]
fn a_replaced_file_reads_as_the_new_one_while_the_old_is_in_use() {
    let dir = TempDir::new().unwrap();
    let files = Files::open(dir.path()).unwrap();
    write(&files, "a.del", b"old");
    write(&files, "other", b"kept");
    let old = files.open_read(Path::new("a.del")).unwrap();
    files.delete(Path::new("a.del")).unwrap();
    write(&files, "a.del", b"new");
    assert_eq!(read(&files, "a.del"), b"new");
    assert_eq!(read(&files.clone(), "a.del"), b"new");
    assert_eq!(read(&files, "other"), b"kept");
    assert_eq!(old.read_bytes().unwrap().as_slice(), b"old");
}

#[test]
fn a_file_put_in_the_place_of_another_is_read_from_then_on() {
    let dir = TempDir::new().unwrap();
    let files = Files::open(dir.path()).unwrap();
    write(&files, "a.del", b"old");
    let old = files.open_read(Path::new("a.del")).unwrap();
    write(&files, "a.del.new", b"new");
    files
        .replace(Path::new("a.del"), Path::new("a.del.new"))
        .unwrap();
    assert_eq!(read(&files, "a.del"), b"new");
    assert_eq!(old.read_bytes().unwrap().as_slice(), b"old");
    assert!(!files.exists(Path::new("a.del.new")).unwrap());
}

#[test]
fn a_new_file_leaves_the_mappings() {
    let dir = TempDir::new().unwrap();
    let files = Files::open(dir.path()).unwrap();
    write(&files, "a", b"a");
    let _in_use = files.open_read(Path::new("a")).unwrap();
    write(&files, "b", b"b");
    assert_eq!(files.mapped().get_cache_info().mmapped.len(), 1);
}

#[test]
fn it_is_the_directory_it_opened() {
    let dir = TempDir::new().unwrap();
    let files = Files::open(dir.path()).unwrap();
    files.atomic_write(Path::new("meta"), b"m").unwrap();
    assert_eq!(files.atomic_read(Path::new("meta")).unwrap(), b"m");
    assert!(files.exists(Path::new("meta")).unwrap());
    assert!(!files.exists(Path::new("none")).unwrap());
    files.sync_directory().unwrap();
    files.delete(Path::new("meta")).unwrap();
    assert!(!dir.path().join("meta").exists());
    let lock = Lock {
        filepath: "lock".into(),
        is_blocking: false,
    };
    let held = files.acquire_lock(&lock).unwrap();
    assert!(files.acquire_lock(&lock).is_err());
    drop(held);
    assert!(Files::open(&dir.path().join("none")).is_err());
}
