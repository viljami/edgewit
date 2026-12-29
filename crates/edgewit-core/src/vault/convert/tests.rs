use std::os::unix::fs::{PermissionsExt, symlink};

use super::*;
use crate::vault::{
    Vault, content,
    keyring::Keyring,
    tests::{files, master},
};

fn vault() -> Vault {
    let dir = tempfile::tempdir().unwrap();
    Vault::new(Keyring::create(dir.path(), &master(7)).unwrap().keys())
}

#[test]
fn every_file_but_the_plain_ones_is_sealed_once() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let at = |name: &str| dir.path().join(name);
    for sub in ["indices/a", "repo", "cluster", "certs"] {
        fs::create_dir_all(at(sub)).unwrap();
    }
    let sealed = ["catalog.json", "indices/a/x.store", "cluster/node.json"];
    let plain = [
        "node.json",
        "encryption.json",
        "repo/x",
        "certs/a.json",
        "a.pem",
    ];
    for name in sealed.iter().chain(&plain) {
        fs::write(at(name), name).unwrap();
    }
    fs::write(at("indices/a/.lock"), "").unwrap();
    // A conversion was stopped while it wrote this one.
    fs::write(at("indices/a/x.store.sealing"), "EDGEW").unwrap();
    fs::write(at("catalog.json.sealing"), "EDGEW").unwrap();
    let except = [at("repo")];
    assert_eq!(find_sealed(dir.path(), &except).unwrap(), None);

    assert_eq!(seal_all(dir.path(), &except, &vault).unwrap(), 3);

    for name in sealed {
        let bytes = fs::read(at(name)).unwrap();
        assert_ne!(bytes, name.as_bytes());
        assert_eq!(content(Some(&vault), bytes).unwrap(), name.as_bytes());
    }
    for name in plain {
        assert_eq!(fs::read(at(name)).unwrap(), name.as_bytes());
    }
    assert_eq!(fs::read(at("indices/a/.lock")).unwrap(), b"");
    assert!(!at("indices/a/x.store.sealing").exists());
    assert!(!at("catalog.json.sealing").exists());
    assert!(find_sealed(dir.path(), &except).unwrap().is_some());
    assert_eq!(foreign(dir.path(), &except).unwrap(), ["a.pem", "certs"]);
    assert_eq!(seal_all(dir.path(), &except, &vault).unwrap(), 0);
}

/// Keys of models and addresses of webhooks among them.
#[test]
fn what_plugins_keep_is_sealed_too() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let names = [
        "_alerting/monitors.json",
        "_anomaly_detection/detectors.json",
        "_flow/flow.json",
        "_ml/ml.json",
        "_notifications/channels.json",
        "_search_relevance/schedules.json",
        "_security/users.json",
        "_transform/transforms.json",
        "async_searches/a",
    ];
    for name in names {
        let path = dir.path().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, "test-token").unwrap();
    }
    assert_eq!(seal_all(dir.path(), &[], &vault).unwrap(), 9);
    assert_eq!(foreign(dir.path(), &[]).unwrap(), [""; 0]);
}

/// `indices` is often a link to a larger disk. What the start leaves plain there, nobody seals later, and what it leaves
/// sealed when encryption is turned off, nobody can read any more.
#[test]
fn files_behind_a_link_are_sealed_and_opened() {
    let (dir, disk, vault) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        vault(),
    );
    let root = dir.path().canonicalize().unwrap();
    fs::create_dir_all(disk.path().join("indices/a")).unwrap();
    fs::create_dir(disk.path().join("repo")).unwrap();
    let files = ["indices/a/x.store", "users.json"].map(|name| disk.path().join(name));
    let plain = ["repo/x", "a.pem"].map(|name| disk.path().join(name));
    for path in files.iter().chain(&plain) {
        fs::write(path, "secret").unwrap();
    }
    let link = |to: &str, from: &str| symlink(disk.path().join(to), root.join(from)).unwrap();
    link("indices", "indices");
    link("users.json", "users.json");
    link("a.pem", "a.pem");
    link("gone", "gone.json");
    // The same files again, and what is to stay plain.
    link("indices", "searchable");
    link("indices", "indices/a/again");
    link("repo", "indices/repo");
    let except = [disk.path().join("repo").canonicalize().unwrap()];
    let read = |path: &PathBuf| fs::read(path).unwrap();

    assert_eq!(seal_all(&root, &except, &vault).unwrap(), 2);

    for path in &files {
        assert_eq!(content(Some(&vault), read(path)).unwrap(), b"secret");
        assert_ne!(read(path), b"secret");
    }
    assert!(plain.iter().all(|path| read(path) == b"secret"));
    assert!(root.join("users.json").is_symlink());
    assert!(find_sealed(&root, &except).unwrap().is_some());

    assert_eq!(open_all(&root, &except, &vault).unwrap(), 2);
    assert!(files.iter().all(|path| read(path) == b"secret"));
}

#[test]
fn a_sealed_file_keeps_who_may_read_it() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let path = dir.path().join("private.json");
    fs::write(&path, "{}").unwrap();
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();

    seal_all(dir.path(), &[], &vault).unwrap();

    let mode = fs::metadata(&path).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
}

#[test]
fn a_file_cut_inside_its_header_is_named() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("cut.json"), "EDGEWIT\u{1}").unwrap();
    let err = seal_all(dir.path(), &[], &vault()).unwrap_err();
    assert!(err.to_string().contains("cut.json: "), "{err}");
}

/// Files of every size around a chunk and around what is opened at once.
#[test]
fn opening_gives_back_what_was_sealed() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let sizes = [1, CHUNK, CHUNK + 1, AT_ONCE * CHUNK, AT_ONCE * CHUNK + 5];
    let content = |size: usize| -> Vec<u8> {
        (0..size)
            .map(|at| u8::try_from(at % 251).unwrap())
            .collect()
    };
    let at = |size: usize| dir.path().join(format!("{size}.json"));
    for size in sizes {
        fs::write(at(size), content(size)).unwrap();
    }
    fs::set_permissions(at(1), fs::Permissions::from_mode(0o600)).unwrap();
    fs::write(dir.path().join("empty.json"), vault.seal(b"").unwrap()).unwrap();
    fs::write(dir.path().join("plain.json"), "plain").unwrap();
    assert_eq!(seal_all(dir.path(), &[], &vault).unwrap(), 6);
    fs::write(dir.path().join("1.json.sealing"), "half").unwrap();

    assert_eq!(open_all(dir.path(), &[], &vault).unwrap(), 7);

    for size in sizes {
        assert_eq!(fs::read(at(size)).unwrap(), content(size), "{size}");
    }
    assert_eq!(fs::read(dir.path().join("empty.json")).unwrap(), b"");
    assert_eq!(fs::read(dir.path().join("plain.json")).unwrap(), b"plain");
    let mode = fs::metadata(at(1)).unwrap().permissions().mode();
    assert_eq!(mode & 0o777, 0o600);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 7);
    assert_eq!(open_all(dir.path(), &[], &vault).unwrap(), 0);
}

#[test]
fn a_damaged_file_stays_as_it_is() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let path = dir.path().join("a.json");
    let mut sealed = vault.seal(b"content").unwrap();
    sealed[HEADER + 1] ^= 1;
    fs::write(&path, &sealed).unwrap();
    let err = open_all(dir.path(), &[], &vault).unwrap_err();
    assert!(err.to_string().contains("a.json: "), "{err}");
    assert_eq!(fs::read(&path).unwrap(), sealed);
}

/// What a crash leaves half written, cut anywhere: files that nothing refers to go, the others stop the start.
#[test]
fn a_half_written_file_goes_when_nothing_refers_to_it() {
    let (dir, vault) = (tempfile::tempdir().unwrap(), vault());
    let index = dir.path().join("indices/tantivy");
    fs::create_dir_all(&index).unwrap();
    let meta = r#"{"segments":[{"segment_id":"66aa96b5-54bd-4f2d-a0a3-98dcb1969aa9"}]}"#;
    fs::write(
        index.join("meta.json"),
        vault.seal(meta.as_bytes()).unwrap(),
    )
    .unwrap();
    let sealed = vault.seal(&[7; 2 * CHUNK]).unwrap();
    let whole = "66aa96b554bd4f2da0a398dcb1969aa9.pos";
    let left = "00000000000000000000000000000001.pos";
    for cut in [8, HEADER + 3, HEADER + SEALED_CHUNK] {
        for name in [left, "a.json.tmp", "a.0.new"] {
            fs::write(index.join(name), &sealed[..cut]).unwrap();
        }
        open_all(dir.path(), &[], &vault).unwrap();
        assert_eq!(files(&index), [index.join("meta.json")], "cut at {cut}");
        assert_eq!(fs::read(index.join("meta.json")).unwrap(), meta.as_bytes());

        for name in [whole, "other.pos", "0000000000000000000000000000000x.pos"] {
            fs::write(index.join(name), &sealed[..cut]).unwrap();
            let err = open_all(dir.path(), &[], &vault).unwrap_err();
            assert!(err.to_string().contains(name), "{err}");
            assert_eq!(files(&index).len(), 2, "no copy stays: {name}");
            fs::remove_file(index.join(name)).unwrap();
        }
    }
}
