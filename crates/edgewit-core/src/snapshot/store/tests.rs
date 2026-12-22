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
