use rstest::rstest;
use toml::{Table, Value};

use super::{KEYS, OPENSEARCH_VARS, apply};

/// A setting that does not work under its own name would leave files readable without a word.
#[test]
fn every_encryption_setting_is_read_under_its_own_name() {
    let keys = KEYS.iter().filter(|key| key.starts_with("encryption."));
    for key in keys {
        assert!(OPENSEARCH_VARS.contains(&(key, key)), "{key}");
    }
}

#[rstest]
#[case::file("key_file", "/key", Value::String("/key".to_owned()))]
#[case::flag("decrypt", "true", Value::Boolean(true))]
fn a_dotted_encryption_setting(#[case] name: &str, #[case] raw: &str, #[case] expected: Value) {
    let mut table = Table::new();
    let var = (format!("encryption.{name}"), raw.to_owned());
    apply(&[var], &mut table).unwrap();
    assert_eq!(table["encryption"][name], expected);
}
