use std::{
    fs,
    path::Path,
    sync::Arc,
    thread,
    time::{Duration, Instant},
};

use tempfile::TempDir;

use super::*;
use crate::{
    atomic_file,
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    shard::Change,
};

/// An obviously fake master key: 32 times the byte `byte`.
pub fn master(byte: u8) -> MasterKey {
    MasterKey::parse(&format!("{byte:02x}").repeat(32)).unwrap()
}

/// A new directory whose files are sealed.
pub fn unlocked() -> TempDir {
    let dir = tempfile::tempdir().unwrap();
    unlock(dir.path(), &master(7), &[]).unwrap();
    dir
}

/// Every file under `dir`.
pub fn files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            found.extend(files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// The files under `dir` that hold something and are not sealed, but for the two that never are.
fn plain(dir: &Path) -> Vec<PathBuf> {
    files(dir)
        .into_iter()
        .filter(|path| !convert::PLAIN.iter().any(|name| path.ends_with(name)))
        .filter(|path| {
            let bytes = fs::read(path).unwrap();
            !bytes.is_empty() && !bytes.starts_with(b"EDGEWIT\x01")
        })
        .collect()
}

/// The files under `dir` that hold `text`.
fn holding(dir: &Path, text: &str) -> Vec<PathBuf> {
    files(dir)
        .into_iter()
        .filter(|path| {
            fs::read(path)
                .unwrap()
                .windows(text.len())
                .any(|part| part == text.as_bytes())
        })
        .collect()
}

fn engine(dir: &Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    engine.recover().unwrap();
    engine
}

fn put(engine: &Engine, id: &str) {
    let (_, shard) = engine.index_for("secretindex", id).unwrap();
    let source = format!(r#"{{"secretfield":"secretvalue {id}"}}"#);
    shard.write(id, |_| Ok(Change::Index(source))).unwrap();
}

fn get(engine: &Engine, id: &str) -> Option<String> {
    let (_, shard) = engine.read_index_for("secretindex", id).unwrap();
    shard.get(id).unwrap().map(|doc| doc.source)
}

/// An index with a committed document and one that is only in the write-ahead log.
fn fill(dir: &Path) {
    let engine = engine(dir);
    let meta = IndexMeta::new("secretindex").unwrap();
    engine.catalog().create(meta).unwrap();
    put(&engine, "committed");
    engine.commit_all().unwrap();
    put(&engine, "logged");
    drop(engine);
    wait_for_stores(dir);
}

/// Waits until tantivy has written every document store under `dir`. A writer that is dropped with a document it has
/// not committed leaves that to a thread nobody joins, which would write a plain file after the others are sealed.
fn wait_for_stores(dir: &Path) {
    let is_unwritten = |path: &PathBuf| {
        path.extension().is_some_and(|end| end == "store") && fs::metadata(path).unwrap().len() == 0
    };
    let start = Instant::now();
    while files(dir).iter().any(is_unwritten) {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "{:?}",
            files(dir)
        );
        thread::sleep(Duration::from_millis(1));
    }
}

fn assert_filled(dir: &Path) {
    let engine = engine(dir);
    for id in ["committed", "logged"] {
        let source = get(&engine, id).unwrap();
        assert_eq!(source, format!(r#"{{"secretfield":"secretvalue {id}"}}"#));
    }
}

#[test]
fn nothing_an_engine_writes_shows_a_name_or_a_value() {
    let dir = unlocked();

    fill(dir.path());

    assert!(files(dir.path()).len() > 8, "{:?}", files(dir.path()));
    for _ in 0..2 {
        assert_eq!(holding(dir.path(), "secret"), [] as [PathBuf; 0]);
        assert_eq!(plain(dir.path()), [] as [PathBuf; 0]);
        assert_filled(dir.path());
    }
}

/// The same directory without a vault shows them, so the test above looks in the right place.
#[test]
fn without_a_vault_files_stay_plain() {
    let dir = tempfile::tempdir().unwrap();

    fill(dir.path());

    let shown = holding(dir.path(), "secret");
    for name in ["catalog.json", ".wal"] {
        assert!(
            shown
                .iter()
                .any(|path| path.to_string_lossy().ends_with(name)),
            "{shown:?}"
        );
    }
    assert!(!plain(dir.path()).is_empty());
    assert!(!is_encrypted(dir.path()));
}

#[test]
fn the_data_a_directory_holds_is_encrypted_when_it_is_first_unlocked() {
    let dir = tempfile::tempdir().unwrap();
    fill(dir.path());
    fs::write(dir.path().join("node.json"), r#"{"version":"secret"}"#).unwrap();

    unlock(dir.path(), &master(7), &[]).unwrap();

    assert!(is_encrypted(dir.path()));
    // An older release has to read its version there.
    assert_eq!(
        holding(dir.path(), "secret"),
        [dir.path().join("node.json")]
    );
    assert_eq!(plain(dir.path()), [] as [PathBuf; 0]);
    assert_filled(dir.path());
}

#[test]
fn an_unlocked_directory_opens_again_with_its_key() {
    let dir = unlocked();
    fill(dir.path());
    let data_key = fs::read(dir.path().join(keyring::FILE)).unwrap();

    unlock(dir.path(), &master(7), &[]).unwrap();

    assert_eq!(fs::read(dir.path().join(keyring::FILE)).unwrap(), data_key);
    assert_filled(dir.path());
}

#[test]
fn a_decrypted_directory_opens_without_a_key() {
    let sealed = unlocked();
    fill(sealed.path());
    // Under a path that this process has not unlocked, as after a restart.
    let parent = tempfile::tempdir().unwrap();
    let dir = parent.path().join("data");
    fs::rename(sealed.path(), &dir).unwrap();

    decrypt(&dir, &master(8), &[]).unwrap_err();
    assert_eq!(holding(&dir, "secret"), [] as [PathBuf; 0]);
    // The second time there is nothing to do.
    for _ in 0..2 {
        decrypt(&dir, &master(7), &[]).unwrap();
        assert!(!is_encrypted(&dir));
        assert!(!dir.join(keyring::FILE).exists());
        assert!(!holding(&dir, "secret").is_empty());
    }
    assert_filled(&dir);
}

#[test]
fn another_key_does_not_open_a_directory() {
    let dir = unlocked();
    let err = unlock(dir.path(), &master(8), &[]).unwrap_err();
    assert_eq!(
        err.to_string(),
        format!(
            "{}: encryption.key_file does not hold the key this data was encrypted with",
            dir.path().join(keyring::FILE).display()
        )
    );
}

#[test]
fn a_directory_without_its_data_keys_is_refused_and_gets_no_new_ones() {
    let dir = unlocked();
    atomic_file::write(dir.path(), "catalog.json", b"{}").unwrap();
    fs::remove_file(dir.path().join(keyring::FILE)).unwrap();

    let err = unlock(dir.path(), &master(7), &[]).unwrap_err();

    assert_eq!(err.kind(), io::ErrorKind::NotFound);
    assert!(
        err.to_string().contains("catalog.json is encrypted"),
        "{err}"
    );
    assert!(!is_encrypted(dir.path()));
}

#[test]
fn a_repository_in_the_directory_stays_plain() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("repo");
    fs::create_dir(&repo).unwrap();
    fs::write(repo.join("snapshot.json"), "old").unwrap();
    let later = dir.path().join("later");

    unlock(dir.path(), &master(7), &[repo.clone(), later.clone()]).unwrap();
    fs::create_dir(&later).unwrap();
    for dir in [&repo, &later] {
        atomic_file::write(dir, "new.json", b"new").unwrap();
        assert_eq!(fs::read(dir.join("new.json")).unwrap(), b"new");
    }

    assert_eq!(fs::read(repo.join("snapshot.json")).unwrap(), b"old");
}

#[test]
fn a_directory_reached_through_a_link_is_the_same_one() {
    let dir = tempfile::tempdir().unwrap();
    let (real, link) = (dir.path().join("real"), dir.path().join("link"));
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, &link).unwrap();

    unlock(&link, &master(7), &[link.join("repo")]).unwrap();

    for path in [&link, &real] {
        assert!(of(&path.join("catalog.json")).is_some());
        assert!(of(&path.join("repo/snapshot.json")).is_none());
    }
    assert!(of(dir.path()).is_none());
}

#[test]
fn a_sealed_file_outside_a_vault_says_what_is_missing() {
    let dir = unlocked();
    atomic_file::write(dir.path(), "a.json", b"{}").unwrap();
    let copy = tempfile::tempdir().unwrap();
    let path = copy.path().join("a.json");
    fs::copy(dir.path().join("a.json"), &path).unwrap();

    let err = atomic_file::read(&path).unwrap_err();

    assert_eq!(
        err.to_string(),
        format!(
            "{}: the file is encrypted: set encryption.key_file",
            path.display()
        )
    );
}

#[test]
fn a_file_of_another_data_key_does_not_open() {
    let vault = of(unlocked().path()).unwrap();
    let mut bytes = vault.seal(b"text").unwrap();
    bytes[12] = 9;
    let err = content(Some(&vault), bytes).unwrap_err();
    assert_eq!(err.to_string(), "sealed with the unknown data key 9");
}

#[test]
fn a_vault_shows_its_cipher_and_no_key() {
    let vault = of(unlocked().path()).unwrap();
    let shown = format!("{vault:?}");
    assert_eq!(
        shown,
        format!("Vault {{ cipher: {:?}, .. }}", Cipher::fastest())
    );
    assert_eq!(format!("{:?}", master(7)), "MasterKey");
}
