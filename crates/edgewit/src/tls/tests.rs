use std::path::Path;

use super::acceptor;

/// A self-signed certificate for `localhost` and its key, written as PEM files in `dir`.
fn write_pair(dir: &Path) -> (std::path::PathBuf, std::path::PathBuf) {
    let certified = rcgen::generate_simple_self_signed(vec!["localhost".to_owned()]).unwrap();
    let cert = dir.join("cert.pem");
    let key = dir.join("key.pem");
    std::fs::write(&cert, certified.cert.pem()).unwrap();
    std::fs::write(&key, certified.signing_key.serialize_pem()).unwrap();
    (cert, key)
}

#[test]
fn a_pem_certificate_and_its_key_make_an_acceptor() {
    let dir = tempfile::tempdir().unwrap();
    let (cert, key) = write_pair(dir.path());
    assert!(acceptor(&cert, &key).is_ok());
}

#[test]
fn a_missing_file_is_named() {
    let dir = tempfile::tempdir().unwrap();
    let (cert, _) = write_pair(dir.path());
    let missing = dir.path().join("nope.pem");
    let err = acceptor(&cert, &missing).err().unwrap();
    assert!(err.starts_with("cannot read tls.key_file"), "{err}");
    let err = acceptor(&missing, &cert).err().unwrap();
    assert!(err.starts_with("cannot read tls.cert_file"), "{err}");
}

#[test]
fn a_file_without_a_certificate_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let (_, key) = write_pair(dir.path());
    let empty = dir.path().join("empty.pem");
    std::fs::write(&empty, "").unwrap();
    let err = acceptor(&empty, &key).err().unwrap();
    assert!(err.contains("holds no PEM certificate"), "{err}");
}

#[test]
fn a_key_of_another_certificate_is_refused_without_quoting_it() {
    let dir = tempfile::tempdir().unwrap();
    let (cert, _) = write_pair(dir.path());
    let other = tempfile::tempdir().unwrap();
    let (_, other_key) = write_pair(other.path());
    let err = acceptor(&cert, &other_key).err().unwrap();
    assert!(
        err.starts_with("tls.key_file does not fit tls.cert_file"),
        "{err}"
    );
    assert!(!err.contains("PRIVATE KEY"), "{err}");
}
