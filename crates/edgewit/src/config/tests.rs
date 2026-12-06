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

const SECRET: &str = "test-secret-value";

fn load_text(text: &str) -> (String, ConfigError) {
    let dir = tempfile::tempdir().expect("create temp dir");
    let path = dir.path().join("edgewit.toml");
    std::fs::write(&path, text).expect("write config file");
    let err = load_file(&path).expect_err("config file is invalid");
    (path.to_str().expect("utf-8 path").to_owned(), err)
}

fn assert_hides_secret(message: &str) {
    assert!(
        !message.contains(SECRET),
        "error must not echo the secret, was: {message}"
    );
}

#[rstest]
#[case::auth_token(
    "data_dir = \"/tmp/x\"\n[auth]\ntoken = \"test-secret-value\"\n",
    "auth.token"
)]
#[case::top_level_token("data_dir = \"/tmp/x\"\ntoken = \"test-secret-value\"\n", "token")]
#[case::limits_password(
    "data_dir = \"/tmp/x\"\n[limits]\npassword = \"test-secret-value\"\n",
    "limits.password"
)]
fn t025_ac1_unknown_key_error_names_key_without_value(#[case] text: &str, #[case] key: &str) {
    let (_, err) = load_text(text);
    let message = err.to_string();

    assert_mentions(&message, &[key]);
    assert_hides_secret(&message);
}

#[test]
fn t025_ac2_parse_error_names_path_and_line_without_source_text() {
    let (path, err) = load_text("data_dir = \"/tmp/x\"\n[auth]\ntoken = \"test-secret-value\n");
    let message = err.to_string();

    assert_mentions(&message, &[&path]);
    // The random temp dir name may contain a "3", so look for the line number outside the path.
    assert_mentions(&message.replace(&path, ""), &["3"]);
    assert_hides_secret(&message);
}

#[test]
fn t025_ac3_unknown_env_var_error_names_var_without_value() {
    let err = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_AUTH__TOKEN", SECRET),
    ])
    .expect_err("EDGEWIT_AUTH__TOKEN is not a config variable");
    let message = err.to_string();

    assert_mentions(&message, &["EDGEWIT_AUTH__TOKEN"]);
    assert_hides_secret(&message);
}

#[test]
fn t025_ac4_known_key_error_still_names_rejected_value() {
    let (_, err) = load_text("data_dir = \"/tmp/x\"\n[auth]\nenabled = \"yes\"\n");

    assert_mentions(&err.to_string(), &["auth.enabled", "yes"]);
}
