use rstest::rstest;

use super::*;
use crate::vault::tests::master;

/// 32 times the byte 7.
const HEX: &str = "0707070707070707070707070707070707070707070707070707070707070707";

#[rstest]
#[case::hex(HEX)]
#[case::hex_with_a_newline(&format!("{HEX}\n"))]
#[case::base64("BwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwc=")]
fn a_key_file_holds_32_bytes_as_text(#[case] text: &str) {
    let dir = tempfile::tempdir().unwrap();
    Keyring::create(dir.path(), &master(7)).unwrap();
    let key = MasterKey::parse(text).unwrap();
    assert!(Keyring::load(dir.path(), &key).unwrap().is_some());
}

#[rstest]
#[case::empty("")]
#[case::password("changeme")]
#[case::short(&HEX[2..])]
#[case::odd(&HEX[1..])]
#[case::long(&format!("{HEX}07"))]
#[case::not_hex("zz07070707070707070707070707070707070707070707070707070707070707")]
#[case::not_ascii("é707070707070707070707070707070707070707070707070707070707070707")]
#[case::base64_of_16_bytes("BwcHBwcHBwcHBwcHBwcHBw==")]
fn anything_else_is_refused_without_quoting_it(#[case] text: &str) {
    assert_eq!(
        MasterKey::parse(text).unwrap_err(),
        "must hold 32 random bytes as 64 hexadecimal digits or in Base64, as `openssl rand -hex 32` prints them"
    );
}

#[test]
fn data_keys_are_random_and_saved_encrypted() {
    let (one, other) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    assert!(Keyring::load(one.path(), &master(7)).unwrap().is_none());

    for dir in [&one, &other] {
        let ring = Keyring::create(dir.path(), &master(7)).unwrap();
        assert_eq!(ring.keys().newest(), 1);
        assert!(ring.keys().get(1).is_some());
        assert!(ring.keys().get(2).is_none());
        assert!(!ring.is_converted());
    }

    let stored = |dir: &tempfile::TempDir| -> Stored {
        serde_json::from_slice(&std::fs::read(dir.path().join(FILE)).unwrap()).unwrap()
    };
    let unwrap = |dir| master(7).unwrap(1, &stored(dir).keys[0].key).unwrap();
    assert_ne!(unwrap(&one), unwrap(&other));
    assert_eq!(master(8).unwrap(1, &stored(&one).keys[0].key), None);
    assert_eq!(master(7).unwrap(2, &stored(&one).keys[0].key), None);
}

#[test]
fn the_end_of_a_conversion_is_remembered() {
    let dir = tempfile::tempdir().unwrap();
    let ring = Keyring::create(dir.path(), &master(7)).unwrap();

    ring.set_converted(dir.path(), true).unwrap();

    let ring = Keyring::load(dir.path(), &master(7)).unwrap().unwrap();
    assert!(ring.is_converted());
}

#[rstest]
#[case::version(r#"{"version":2,"converted":true,"keys":[{"id":1,"key":""}]}"#)]
#[case::no_keys(r#"{"version":1,"converted":true,"keys":[]}"#)]
fn a_file_of_another_format_is_refused(#[case] text: &str) {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join(FILE), text).unwrap();
    let err = Keyring::load(dir.path(), &master(7)).err().unwrap();
    assert!(
        err.to_string()
            .ends_with("encryption.json: this release does not know its format"),
        "{err}"
    );
}

#[test]
fn a_shared_key_has_an_id_and_names_content_by_itself() {
    let keys = |byte: u8| Keys::shared(&format!("{byte:02x}").repeat(32)).unwrap();
    let id = keys(7).newest();
    // A repository names it, so it stays the same in every release.
    assert_eq!(id, 625_600_140);
    assert!(keys(7).get(id).is_some());
    assert_ne!(keys(8).newest(), id);

    let name = |byte, content: &[u8]| {
        keys(byte)
            .names(content)
            .next()
            .unwrap()
            .unwrap()
            .as_ref()
            .to_vec()
    };
    assert_eq!(name(7, b"a"), name(7, b"a"));
    assert_ne!(name(7, b"a"), name(7, b"b"));
    assert_ne!(name(7, b"a"), name(8, b"a"));
    assert_eq!(
        Keys::shared("changeme").err(),
        MasterKey::parse("changeme").err()
    );
}

#[test]
fn a_changed_key_opens_the_old_data_keys_and_a_new_one() {
    let dir = tempfile::tempdir().unwrap();
    let change = |old, new| Keyring::change(dir.path(), &master(old), &master(new)).unwrap();
    assert!(!change(7, 8), "nothing is encrypted yet");
    let ring = Keyring::create(dir.path(), &master(7)).unwrap();
    ring.set_converted(dir.path(), true).unwrap();
    let before = std::fs::read(dir.path().join(FILE)).unwrap();
    assert!(!change(6, 8), "neither key opens it");
    assert!(!change(6, 7), "it has the new key already");
    assert_eq!(std::fs::read(dir.path().join(FILE)).unwrap(), before);

    assert!(change(7, 8));

    assert!(Keyring::load(dir.path(), &master(7)).is_err());
    let ring = Keyring::load(dir.path(), &master(8)).unwrap().unwrap();
    assert!(ring.is_converted());
    assert_eq!(ring.keys().newest(), 2);
    assert!(ring.keys().get(1).is_some());
    assert!(!change(7, 8), "a second start has nothing to do");
}

#[test]
fn an_old_shared_key_opens_and_a_new_one_seals() {
    let keys = |byte: u8| Keys::shared(&format!("{byte:02x}").repeat(32)).unwrap();
    let both = keys(8).after(keys(7));
    assert_eq!(both.newest(), keys(8).newest());
    assert!(both.get(keys(7).newest()).is_some());
    let names = |keys: Keys| -> Vec<Vec<u8>> {
        let names = keys.names(b"a");
        names.map(|name| name.unwrap().as_ref().to_vec()).collect()
    };
    assert_eq!(names(both), [names(keys(8)), names(keys(7))].concat());
}

/// Taken for a missing one, it would be replaced by new keys, and the data would be lost.
#[test]
fn a_file_that_cannot_be_read_is_not_a_missing_one() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    let err = Keyring::load(dir.path(), &master(7)).err().unwrap();
    assert_ne!(err.kind(), std::io::ErrorKind::NotFound);
}
