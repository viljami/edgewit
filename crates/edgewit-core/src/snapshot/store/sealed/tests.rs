use std::fs;

use rstest::rstest;
use tempfile::TempDir;

use super::{super::FsStore, *};
use crate::{
    snapshot::blobs::{self, GRACE, List},
    vault::keyring::Keys,
    wal::{Op, Record},
};

/// Obviously fake keys: one byte, 32 times.
fn vault(byte: u8) -> Arc<Vault> {
    let keys = Keys::shared(&format!("{byte:02x}").repeat(32)).unwrap();
    Arc::new(Vault::new(keys))
}

/// The repository in `dir`, as a node with `vault` opens it.
fn store(dir: &TempDir, vault: Option<Arc<Vault>>) -> SealedStore {
    SealedStore::new(Arc::new(FsStore::new(dir.path())), vault)
}

fn record(source: &str) -> Record {
    Record {
        seq_no: 0,
        op: Op::Index,
        id: "1".to_owned(),
        version: 1,
        source: Some(source.to_owned()),
        routing: None,
    }
}

#[rstest]
#[case::empty(0)]
#[case::small(5)]
#[case::one_chunk(vault::format::CHUNK)]
#[case::many_chunks(3 * vault::format::CHUNK + 1)]
fn an_object_is_sealed_and_has_the_size_of_its_content(#[case] len: usize) {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir, Some(vault(7)));
    let content = vec![b'x'; len];

    store.write("s/a.json", &content).unwrap();

    assert_eq!(store.read("s/a.json").unwrap(), Some(content));
    assert_eq!(store.size("s/a.json").unwrap(), Some(len as u64));
    let bytes = fs::read(dir.path().join("s/a.json")).unwrap();
    assert!(bytes.starts_with(b"EDGEWIT\x01"));
    assert_eq!(store.read("s/b.json").unwrap(), None);
    assert_eq!(store.size("s/b.json").unwrap(), None);
}

#[test]
fn another_device_reads_it_with_the_same_key_alone() {
    let dir = tempfile::tempdir().unwrap();
    store(&dir, Some(vault(7))).write("a", b"secret").unwrap();

    assert_eq!(
        store(&dir, Some(vault(7))).read("a").unwrap().unwrap(),
        b"secret"
    );
    for (vault, why) in [
        (None, "is encrypted: set encryption.repository_key_file"),
        (
            Some(vault(8)),
            "is encrypted with another key than encryption.repository_key_file holds",
        ),
    ] {
        let store = store(&dir, vault);
        let err = store.read("a").unwrap_err();
        assert_eq!(err.to_string(), format!("[a]: the repository {why}"));
        let err = store.write("b", b"").unwrap_err();
        assert_eq!(err.to_string(), format!("the repository {why}"));
    }
    assert!(!dir.path().join("b").exists());
}

#[test]
fn a_repository_that_was_never_encrypted_stays_as_it_is() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir, None);
    store.write("a", b"plain").unwrap();
    assert_eq!(fs::read(dir.path().join("a")).unwrap(), b"plain");
    assert_eq!(store.read("a").unwrap().unwrap(), b"plain");
    assert_eq!(store.size("a").unwrap(), Some(5));
    assert!(!dir.path().join(MARKER).exists());
}

/// A snapshot from before stays readable, and the next one leaves nothing in it to compare with.
#[test]
fn chunks_have_other_names_once_the_repository_is_encrypted() {
    let dir = tempfile::tempdir().unwrap();
    let records = [record(r#"{"a":1}"#)];
    let before = blobs::write(&store(&dir, None), records.iter().cloned().map(Ok)).unwrap();

    let store = store(&dir, Some(vault(7)));
    let after = blobs::write(&store, records.iter().cloned().map(Ok)).unwrap();

    assert_ne!(before.blobs(), after.blobs());
    for list in [&before, &after] {
        assert_eq!(blobs::read(&store, list.blobs()).unwrap(), records);
    }
    let List::Described { incremental, .. } =
        blobs::write(&store, records.iter().cloned().map(Ok)).unwrap()
    else {
        panic!("no description");
    };
    assert_eq!(incremental.file_count, 0, "the chunk is there already");
    let id = &after.blobs()[0];
    store
        .write(&format!("_blobs/{id}.json"), b"something else")
        .unwrap();
    let err = blobs::read(&store, after.blobs()).unwrap_err();
    assert!(err.to_string().contains("is damaged"), "{err}");
}

#[test]
fn everything_else_is_the_repositorys_own() {
    let dir = tempfile::tempdir().unwrap();
    let store = store(&dir, Some(vault(7)));
    for key in ["s/a", "s/b", "t/a"] {
        store.write(key, b"").unwrap();
    }
    assert_eq!(store.location(), dir.path().display().to_string());
    assert_eq!(store.children("").unwrap(), ["s", "t"]);
    assert_eq!(store.list("s").unwrap().len(), 2);
    assert!(store.touch("s/a").unwrap());
    assert!(!store.touch("s/c").unwrap());
    store.remove("s/a").unwrap();
    assert_eq!(store.list("s").unwrap().len(), 1);
    store.remove_all("s").unwrap();
    assert_eq!(store.children("").unwrap(), ["t"]);
    assert_eq!(blobs::collect_garbage(&store, GRACE).unwrap().blobs, 0);
}

/// Both keys on every node first, then the new one alone once the old snapshots are gone.
#[test]
fn a_changed_key_reads_the_old_snapshots_and_writes_new_ones() {
    let dir = tempfile::tempdir().unwrap();
    let records = [record(r#"{"a":1}"#)];
    let old = blobs::write(
        &store(&dir, Some(vault(7))),
        records.iter().cloned().map(Ok),
    )
    .unwrap();
    let keys = |byte: u8| Keys::shared(&format!("{byte:02x}").repeat(32)).unwrap();
    let both = store(&dir, Some(Arc::new(Vault::new(keys(8).after(keys(7))))));
    assert_eq!(blobs::read(&both, old.blobs()).unwrap(), records);

    let new = blobs::write(&both, records.iter().cloned().map(Ok)).unwrap();

    assert_ne!(old.blobs(), new.blobs());
    let alone = store(&dir, Some(vault(8)));
    assert_eq!(blobs::read(&alone, new.blobs()).unwrap(), records);
    blobs::read(&alone, old.blobs()).unwrap_err();
    assert_eq!(
        blobs::write(&alone, records.iter().cloned().map(Ok))
            .unwrap()
            .blobs(),
        new.blobs()
    );
}

/// Every node and every start checks it, and an object store charges for each write.
#[test]
fn the_marker_is_written_once() {
    let dir = tempfile::tempdir().unwrap();
    let marker = dir.path().join(MARKER);
    store(&dir, Some(vault(7))).write("a", b"1").unwrap();
    // The same content in other words, to tell it from one written again.
    let mut same = fs::read(&marker).unwrap();
    same.push(b'\n');
    fs::write(&marker, &same).unwrap();

    store(&dir, Some(vault(7))).write("b", b"2").unwrap();

    assert_eq!(fs::read(&marker).unwrap(), same);
}
