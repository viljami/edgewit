use super::*;

fn store() -> (tempfile::TempDir, FsStore) {
    let dir = tempfile::tempdir().unwrap();
    let store = FsStore::new(dir.path());
    (dir, store)
}

#[test]
fn objects_are_written_read_listed_and_removed_by_key() {
    let (_dir, store) = store();
    store.write("s1/indices/logs/0.blobs.json", b"[]").unwrap();
    store.write("s1/snapshot.json", b"{}").unwrap();
    store.write("_blobs/a.json", b"abc").unwrap();

    assert_eq!(
        store.read("s1/snapshot.json").unwrap(),
        Some(b"{}".to_vec())
    );
    assert_eq!(store.read("s1/missing.json").unwrap(), None);
    assert_eq!(store.size("_blobs/a.json").unwrap(), Some(3));
    assert_eq!(store.size("s1").unwrap(), None, "a directory is no object");
    assert_eq!(store.children("").unwrap(), ["_blobs", "s1"]);
    assert_eq!(store.children("s1/indices").unwrap(), ["logs"]);
    let keys: Vec<String> = store
        .list("s1")
        .unwrap()
        .into_iter()
        .map(|object| object.key)
        .collect();
    assert_eq!(keys, ["s1/indices/logs/0.blobs.json", "s1/snapshot.json"]);

    assert!(store.touch("_blobs/a.json").unwrap());
    assert!(!store.touch("_blobs/b.json").unwrap());
    store.remove("_blobs/a.json").unwrap();
    store.remove("_blobs/a.json").unwrap();
    assert_eq!(store.size("_blobs/a.json").unwrap(), None);
    store.remove_all("s1").unwrap();
    assert!(store.list("s1").unwrap().is_empty());
}

#[test]
fn no_key_leaves_the_directory_and_the_root_is_not_removed() {
    let (dir, store) = store();
    for key in ["../out", "a/../../out", "/abs", "a//b"] {
        for refused in [
            store.write(key, b"x").unwrap_err(),
            store.read(key).unwrap_err(),
        ] {
            assert_eq!(refused.to_string(), format!("not a plain key: {key}"));
        }
    }
    let refused = store.remove_all("").unwrap_err();
    assert_eq!(refused.to_string(), "will not remove the whole store");
    assert!(dir.path().is_dir());
}

/// A write goes through a temporary file, and a snapshot may be deleted at any time, so a listing meets files that
/// are gone when it looks at them (issue #249).
#[test]
fn a_listing_passes_over_files_that_go_meanwhile() {
    let (dir, store) = store();
    let blobs = dir.path().join("_blobs");
    std::fs::create_dir(&blobs).unwrap();
    std::thread::scope(|scope| {
        let writer = scope.spawn(|| {
            for _ in 0..20_000 {
                std::fs::write(blobs.join("a.json.tmp"), b"abc").unwrap();
                std::fs::remove_file(blobs.join("a.json.tmp")).unwrap();
            }
        });
        while !writer.is_finished() {
            store.list("").unwrap();
        }
    });
}

/// The snapshot's own writer discards what is left of a deleted snapshot while the delete still removes it.
#[test]
fn two_removals_of_one_prefix_both_succeed() {
    let (dir, store) = store();
    for _ in 0..500 {
        for index in 0..8 {
            let index = dir.path().join(format!("s1/indices/{index}"));
            std::fs::create_dir_all(&index).unwrap();
            std::fs::write(index.join("0.blobs.json"), b"[]").unwrap();
        }
        std::thread::scope(|scope| {
            let other = scope.spawn(|| store.remove_all("s1"));
            store.remove_all("s1").unwrap();
            other.join().unwrap().unwrap();
        });
        assert!(!dir.path().join("s1").exists());
    }
}

/// The nodes of a cluster share the directory. Each marks a new repository as encrypted at its first write, and equal
/// documents of two shards are one chunk.
#[test]
fn writers_of_one_key_at_the_same_time_all_succeed() {
    let (dir, _) = store();
    let contents = b"abcd".map(|byte| vec![byte; 100_000]);
    std::thread::scope(|scope| {
        for content in &contents {
            let node = FsStore::new(dir.path());
            let contents = &contents;
            scope.spawn(move || {
                for _ in 0..50 {
                    node.write("a.json", content).unwrap();
                    let read = node.read("a.json").unwrap().unwrap();
                    assert!(contents.contains(&read), "{} bytes", read.len());
                }
            });
        }
    });
    let left = std::fs::read_dir(dir.path()).unwrap().count();
    assert_eq!(left, 1, "no temporary file stays");
}

#[test]
fn a_write_that_fails_leaves_no_temporary_file() {
    let (dir, store) = store();
    std::fs::create_dir(dir.path().join("a.json")).unwrap();
    store.write("a.json", b"[]").unwrap_err();
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
