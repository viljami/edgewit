use rstest::rstest;
use serde_json::{Value, json};

use super::Manifest;

fn manifest() -> Value {
    json!({
        "url": "https://example.com/db.zip", "db_name": "db.csv", "sha256_hash": "abc", "valid_for_in_days": 30,
        "updated_at_in_epoch_milli": 1_700_000_000_000_i64, "provider": "example", "more": [],
    })
}

fn with(name: &str, value: Value) -> Result<Manifest, String> {
    let mut manifest = manifest();
    manifest[name] = value;
    Manifest::parse(manifest.to_string().as_bytes())
}

#[test]
fn a_manifest_is_read() {
    let read = with("more", json!({})).unwrap();
    let wanted = Manifest {
        url: "https://example.com/db.zip".to_owned(),
        db_name: "db.csv".to_owned(),
        sha256_hash: "abc".to_owned(),
        valid_for_in_days: Some(30),
        updated_at: 1_700_000_000_000,
        provider: "example".to_owned(),
    };
    assert_eq!(read, wanted);
    let forever = with("valid_for_in_days", Value::Null).unwrap();
    assert_eq!(forever.valid_for_in_days, None);
    let as_text = with("valid_for_in_days", json!("7")).unwrap();
    assert_eq!(as_text.valid_for_in_days, Some(7));
}

#[rstest]
#[case::no_url("url", Value::Null, "Required [url]")]
#[case::no_name("db_name", Value::Null, "Required [db_name]")]
#[case::no_hash("sha256_hash", Value::Null, "Required [sha256_hash]")]
#[case::no_provider("provider", Value::Null, "Required [provider]")]
#[case::no_time(
    "updated_at_in_epoch_milli",
    Value::Null,
    "Required [updated_at_in_epoch_milli]"
)]
#[case::number("url", json!(3), "[datasource_manifest] failed to parse field [url]")]
#[case::word("valid_for_in_days", json!("x"), "[datasource_manifest] failed to parse field [valid_for_in_days]")]
#[case::list("valid_for_in_days", json!([]), "[datasource_manifest] failed to parse field [valid_for_in_days]")]
fn a_wrong_field_is_named(#[case] name: &str, #[case] value: Value, #[case] why: &str) {
    assert_eq!(with(name, value), Err(why.to_owned()));
}

#[test]
fn only_an_object_is_a_manifest() {
    let why = "[datasource_manifest] Expected START_OBJECT".to_owned();
    assert_eq!(Manifest::parse(b"[]"), Err(why));
    assert!(Manifest::parse(b"<html>").is_err());
    assert!(Manifest::parse(b"").is_err());
}
