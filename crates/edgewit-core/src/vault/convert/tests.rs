use std::os::unix::fs::PermissionsExt;

use super::*;
use crate::vault::{Vault, content, keyring::Keyring, tests::master};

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
