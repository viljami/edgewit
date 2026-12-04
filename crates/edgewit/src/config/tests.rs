use std::path::{Path, PathBuf};

use rstest::rstest;

use super::{Config, ConfigError, load};

fn env(vars: &[(&str, &str)]) -> Vec<(String, String)> {
    vars.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

fn load_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
    load(Vec::<String>::new(), env(vars))
}

fn load_file(path: &Path) -> Result<Config, ConfigError> {
    let args = [
        "--config".to_owned(),
        path.to_str().expect("utf-8 path").to_owned(),
    ];
    load(args, Vec::new())
}

fn assert_mentions(message: &str, needles: &[&str]) {
    for needle in needles {
        assert!(
            message.contains(needle),
            "error should contain {needle:?}, was: {message}"
        );
    }
}

#[rstest]
#[case::integer_text("123")]
#[case::boolean_text("true")]
fn t026_ac1_env_basic_username_is_kept_verbatim(#[case] username: &str) {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_AUTH__BASIC_USERNAME", username),
    ])
    .unwrap_or_else(|err| panic!("{username:?} is a valid user name: {err}"));

    assert_eq!(config.auth.basic_username, username);
}

#[test]
fn t026_ac1_env_data_dir_is_kept_verbatim() {
    let config = load_env(&[("EDGEWIT_DATA_DIR", "1")])
        .unwrap_or_else(|err| panic!("\"1\" is a valid data_dir: {err}"));

    assert_eq!(config.data_dir, PathBuf::from("1"));
}

#[rstest]
#[case::log_level("EDGEWIT_LOG__LEVEL", "1")]
#[case::bind("EDGEWIT_BIND", "123")]
fn t026_ac2_env_string_key_is_still_validated(#[case] var: &str, #[case] value: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (var, value)])
        .expect_err("value is not valid for the key");

    assert_mentions(&err.to_string(), &[var, value]);
}

#[rstest]
#[case::writer_memory_mb("EDGEWIT_WRITER_MEMORY_MB", "fifty")]
#[case::auth_enabled("EDGEWIT_AUTH__ENABLED", "yes")]
#[case::max_body_bytes("EDGEWIT_LIMITS__MAX_BODY_BYTES", "lots")]
fn t026_ac3_env_numeric_or_boolean_key_rejects_wrong_type(#[case] var: &str, #[case] value: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (var, value)])
        .expect_err("value has the wrong type for the key");

    assert_mentions(&err.to_string(), &[var, value]);
}

#[test]
fn t026_ac4_empty_data_dir_in_file_is_rejected() {
    let dir = tempfile::tempdir().expect("create temp dir");
    let path = dir.path().join("edgewit.toml");
    std::fs::write(&path, "data_dir = \"\"\n").expect("write config file");

    let err = load_file(&path).expect_err("an empty data_dir is not a data_dir");

    assert_mentions(&err.to_string(), &["data_dir"]);
}

#[test]
fn t026_ac4_empty_data_dir_in_env_is_rejected() {
    let err =
        load_env(&[("EDGEWIT_DATA_DIR", "")]).expect_err("an empty data_dir is not a data_dir");

    assert_mentions(&err.to_string(), &["EDGEWIT_DATA_DIR"]);
}
