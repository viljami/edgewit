use std::path::{Path, PathBuf};

use rstest::{fixture, rstest};
use tempfile::TempDir;

use super::{Config, ConfigError, Level, line_column, load};
use crate::config::security::AuditType;

fn env(vars: &[(&str, &str)]) -> Vec<(String, String)> {
    vars.iter()
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

pub(super) fn load_env(vars: &[(&str, &str)]) -> Result<Config, ConfigError> {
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
fn t026_ac1_env_node_name_is_kept_verbatim(#[case] name: &str) {
    let config = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), ("EDGEWIT_NODE__NAME", name)])
        .unwrap_or_else(|err| panic!("{name:?} is a valid node name: {err}"));

    assert_eq!(config.node.name, name);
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
#[case::security_enabled("EDGEWIT_SECURITY__ENABLED", "yes")]
#[case::max_body_bytes("EDGEWIT_LIMITS__MAX_BODY_BYTES", "lots")]
#[case::api_tokens_enabled("EDGEWIT_SECURITY__API_TOKENS__ENABLED", "yes")]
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
#[case::tls_token(
    "data_dir = \"/tmp/x\"\n[tls]\ntoken = \"test-secret-value\"\n",
    "tls.token"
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
    let (path, err) = load_text("data_dir = \"/tmp/x\"\n[tls]\ntoken = \"test-secret-value\n");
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
        ("EDGEWIT_TLS__TOKEN", SECRET),
    ])
    .expect_err("EDGEWIT_TLS__TOKEN is not a config variable");
    let message = err.to_string();

    assert_mentions(&message, &["EDGEWIT_TLS__TOKEN"]);
    assert_hides_secret(&message);
}

#[test]
fn t025_ac4_known_key_error_still_names_rejected_value() {
    let (_, err) = load_text("data_dir = \"/tmp/x\"\n[security]\nenabled = \"yes\"\n");

    assert_mentions(&err.to_string(), &["security.enabled", "yes"]);
}

/// A temporary directory that holds config files for one test.
#[fixture]
fn config_dir() -> TempDir {
    tempfile::tempdir().expect("create temp dir")
}

fn write_file(dir: &TempDir, name: &str, text: &str) -> String {
    let path = dir.path().join(name);
    std::fs::write(&path, text).expect("write config file");
    path.to_str().expect("utf-8 path").to_owned()
}

#[test]
fn t024_ac1_defaults_fill_every_unset_key() {
    let config =
        load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x")]).expect("data_dir is the only required key");

    assert_eq!(config.bind, "0.0.0.0:9200".parse().expect("socket address"));
    assert_eq!(config.data_dir, PathBuf::from("/tmp/x"));
    assert_eq!(config.index_definitions_dir, None);
    assert_eq!(config.writer_memory_mb, 50);
    assert_eq!(config.limits.max_body_bytes, 104_857_600);
    assert_eq!(config.limits.max_concurrent_streams, 100);
    assert_eq!(config.limits.max_connections, 1024);
    assert_eq!(config.log.level, Level::Info);
    assert!(config.security.enabled);
}

#[rstest]
fn t024_ac2_edgewit_config_names_the_file(config_dir: TempDir) {
    let path = write_file(
        &config_dir,
        "a.toml",
        "data_dir = \"/tmp/a\"\nwriter_memory_mb = 20\n",
    );

    let config = load_env(&[("EDGEWIT_CONFIG", &path)]).expect("the file sets data_dir");

    assert_eq!(config.data_dir, PathBuf::from("/tmp/a"));
    assert_eq!(config.writer_memory_mb, 20);
}

#[rstest]
fn t024_ac2_config_arg_wins_over_edgewit_config(config_dir: TempDir) {
    let arg_path = write_file(
        &config_dir,
        "a.toml",
        "data_dir = \"/tmp/a\"\nwriter_memory_mb = 20\n",
    );
    let env_path = write_file(&config_dir, "b.toml", "data_dir = \"/tmp/b\"\n");

    let config = load(
        ["--config".to_owned(), arg_path],
        env(&[("EDGEWIT_CONFIG", &env_path)]),
    )
    .expect("both files are valid");

    assert_eq!(config.data_dir, PathBuf::from("/tmp/a"));
}

#[test]
fn t024_ac3_non_edgewit_vars_are_ignored() {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("PATH", "/usr/bin"),
        ("HOME", "/home/test"),
    ])
    .unwrap_or_else(|err| panic!("these variables are not config keys: {err}"));

    assert_eq!(config.data_dir, PathBuf::from("/tmp/x"));
}

#[rstest]
fn t024_ac4_env_over_file_over_defaults_keeping_file_siblings(config_dir: TempDir) {
    let path = write_file(
        &config_dir,
        "edgewit.toml",
        "data_dir = \"/tmp/a\"\nwriter_memory_mb = 20\n\
         [log]\nlevel = \"debug\"\n\
         [limits]\nmax_body_bytes = 1000\nmax_concurrent_streams = 7\n",
    );

    let config = load(
        ["--config".to_owned(), path],
        env(&[
            ("EDGEWIT_LIMITS__MAX_CONCURRENT_STREAMS", "9"),
            ("EDGEWIT_LIMITS__MAX_CONNECTIONS", "12"),
            ("EDGEWIT_WRITER_MEMORY_MB", "30"),
        ]),
    )
    .expect("file and env are valid");

    assert_eq!(config.limits.max_concurrent_streams, 9);
    assert_eq!(config.limits.max_connections, 12);
    assert_eq!(config.writer_memory_mb, 30);
    assert_eq!(config.limits.max_body_bytes, 1000);
    assert_eq!(config.log.level, Level::Debug);
    assert_eq!(config.bind, "0.0.0.0:9200".parse().expect("socket address"));
}

#[rstest]
#[case::edgewits("EDGEWIT_INDEXING_PRESSURE__MEMORY__LIMIT")]
#[case::opensearchs("indexing_pressure.memory.limit")]
fn the_indexing_pressure_limit_comes_from_the_environment(#[case] name: &str) {
    let config = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (name, "64mb")]).expect("valid");
    assert_eq!(config.indexing_pressure.memory.limit, "64mb");

    let error = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (name, "lots")]).expect_err("no size");
    assert_eq!(
        error.to_string(),
        format!(
            "invalid config: indexing_pressure.memory.limit (from {name}) = \"lots\": must be a percentage of memory, \
             such as 10%, or a size, such as 64mb"
        )
    );
}

#[test]
fn api_keys_are_turned_on_from_the_environment() {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_SECURITY__API_TOKENS__ENABLED", "true"),
        ("EDGEWIT_SECURITY__API_TOKENS__MAX_TOKENS", "7"),
    ])
    .expect("valid");

    assert!(config.security.api_tokens.enabled);
    assert_eq!(config.security.api_tokens.max_tokens, 7);
}

/// A parse error's (line, column), 1-based; the column counts chars, so `é` (2 bytes) is one column (T-69).
#[rstest]
#[case::first_char("x", 0, (1, 1))]
#[case::first_char_of_line_two("a = 1\nx", 6, (2, 1))]
#[case::inside_line_two("a = 1\nbb = 2", 10, (2, 5))]
#[case::after_multibyte_char("a = 1\nb = \"é\" !", 15, (2, 9))]
fn line_column_counts_lines_and_chars(
    #[case] text: &str,
    #[case] offset: usize,
    #[case] expected: (usize, usize),
) {
    assert_eq!(line_column(text, offset), expected);
}

#[test]
fn retention_check_interval_defaults_to_an_hour_and_reads_the_environment() {
    let config = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x")]).expect("defaults");
    assert_eq!(config.retention.check_interval_secs, 3600);
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_RETENTION__CHECK_INTERVAL_SECS", "1"),
    ])
    .expect("one second");
    assert_eq!(config.retention.check_interval_secs, 1);
}

#[rstest]
#[case("0")]
#[case("soon")]
fn retention_check_interval_is_at_least_one_second(#[case] value: &str) {
    let err = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_RETENTION__CHECK_INTERVAL_SECS", value),
    ])
    .expect_err("refused interval");
    assert_mentions(
        &err.to_string(),
        &["EDGEWIT_RETENTION__CHECK_INTERVAL_SECS", value],
    );
}

#[test]
fn tls_files_come_from_the_environment_together() {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/tmp/x"),
        ("EDGEWIT_TLS__CERT_FILE", "/certs/cert.pem"),
        ("EDGEWIT_TLS__KEY_FILE", "/certs/key.pem"),
    ])
    .unwrap();
    assert_eq!(
        config.tls.files(),
        Some((Path::new("/certs/cert.pem"), Path::new("/certs/key.pem")))
    );
    assert_eq!(
        load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x")])
            .unwrap()
            .tls
            .files(),
        None
    );
}

#[rstest]
#[case::cert_without_key("EDGEWIT_TLS__CERT_FILE", "tls.key_file")]
#[case::key_without_cert("EDGEWIT_TLS__KEY_FILE", "tls.cert_file")]
fn tls_needs_both_files(#[case] var: &str, #[case] missing: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/tmp/x"), (var, "/certs/x.pem")]).unwrap_err();
    assert!(err.to_string().contains(missing), "{err}");
}

#[test]
fn path_repo_is_a_list_from_the_environment_or_the_opensearch_variable() {
    let ours = load_env(&[("EDGEWIT_DATA_DIR", "/d"), ("EDGEWIT_PATH__REPO", "/a, /b")]).unwrap();
    assert_eq!(ours.path.repo, [Path::new("/a"), Path::new("/b")]);
    let theirs = load_env(&[("EDGEWIT_DATA_DIR", "/d"), ("path.repo", "/backups")]).unwrap();
    assert_eq!(theirs.path.repo, [Path::new("/backups")]);
    assert!(
        load_env(&[("EDGEWIT_DATA_DIR", "/d")])
            .unwrap()
            .path
            .repo
            .is_empty()
    );
}

#[rstest]
#[case::disable_plugin(&[("DISABLE_SECURITY_PLUGIN", "true")], false)]
#[case::setting_true(&[("plugins.security.disabled", "true")], false)]
#[case::setting_false(&[("plugins.security.disabled", "false")], true)]
#[case::edgewit_wins(
    &[("plugins.security.disabled", "true"), ("EDGEWIT_SECURITY__ENABLED", "true")],
    true
)]
fn opensearch_security_switches_set_security_enabled(
    #[case] vars: &[(&str, &str)],
    #[case] enabled: bool,
) {
    let mut all = vec![("EDGEWIT_DATA_DIR", "/d")];
    all.extend_from_slice(vars);
    let config = load_env(&all).unwrap();
    assert_eq!(config.security.enabled, enabled);
}

#[rstest]
#[case::default(&[], AuditType::None, "'security-auditlog-'YYYY.MM.dd")]
#[case::edgewit(
    &[("EDGEWIT_SECURITY__AUDIT__TYPE", "internal_opensearch"), ("EDGEWIT_SECURITY__AUDIT__INDEX", "'audit-'YYYY")],
    AuditType::InternalOpensearch,
    "'audit-'YYYY"
)]
#[case::opensearch(
    &[("plugins.security.audit.type", "log4j"), ("plugins.security.audit.config.index", "audit")],
    AuditType::Log4j,
    "audit"
)]
fn audit_type_and_index_come_from_either_variable(
    #[case] vars: &[(&str, &str)],
    #[case] kind: AuditType,
    #[case] index: &str,
) {
    let mut all = vec![("EDGEWIT_DATA_DIR", "/d")];
    all.extend_from_slice(vars);
    let config = load_env(&all).unwrap();
    assert_eq!(config.security.audit.kind, kind);
    assert_eq!(config.security.audit.index, index);
}

#[test]
fn an_audit_type_edgewit_does_not_have_is_refused() {
    let err = load_env(&[
        ("EDGEWIT_DATA_DIR", "/d"),
        ("plugins.security.audit.type", "noop"),
    ])
    .unwrap_err();
    assert!(err.0.contains("unknown variant `noop`"), "{err}");
}

#[test]
fn disable_security_plugin_other_than_true_changes_nothing() {
    let config = load_env(&[
        ("EDGEWIT_DATA_DIR", "/d"),
        ("DISABLE_SECURITY_PLUGIN", "false"),
    ])
    .unwrap();
    assert!(config.security.enabled);
}

#[test]
fn security_disabled_setting_must_be_a_boolean() {
    let err = load_env(&[
        ("EDGEWIT_DATA_DIR", "/d"),
        ("plugins.security.disabled", "nope"),
    ])
    .unwrap_err();
    assert_mentions(
        &err.to_string(),
        &[
            "security.enabled",
            "(from plugins.security.disabled)",
            "nope",
        ],
    );
}

#[rstest]
#[case::token("EDGEWIT_AUTH_TOKEN")]
#[case::enabled("EDGEWIT_AUTH__ENABLED")]
#[case::token_file("EDGEWIT_AUTH__TOKEN_FILE")]
fn the_removed_token_variables_stop_startup_and_say_what_to_use(#[case] var: &str) {
    let err = load_env(&[("EDGEWIT_DATA_DIR", "/d"), (var, "test-token")]).unwrap_err();

    assert_eq!(
        err.to_string(),
        format!(
            "{var} is no longer supported: Edgewit 3.0 removed the token (auth.*); use security.enabled with \
             internal users, as in OpenSearch (OPENSEARCH_INITIAL_ADMIN_PASSWORD creates the user admin), or \
             DISABLE_SECURITY_PLUGIN=true. See Upgrading to 3.0"
        )
    );
}

#[test]
fn the_removed_auth_table_stops_startup_without_echoing_it() {
    let (_, err) = load_text("data_dir = \"/tmp/x\"\n[auth]\nenabled = true\n");

    assert_eq!(
        err.to_string(),
        "auth is no longer supported: Edgewit 3.0 removed the token (auth.*); use security.enabled with internal \
         users, as in OpenSearch (OPENSEARCH_INITIAL_ADMIN_PASSWORD creates the user admin), or \
         DISABLE_SECURITY_PLUGIN=true. See Upgrading to 3.0"
    );
}

#[rstest]
#[case::ours("EDGEWIT_INGEST__GEOIP__DATABASE_PATH")]
#[case::theirs("ingest.geoip.database_path")]
fn the_directory_of_geoip_databases_comes_from_the_environment(#[case] var: &str) {
    let given = load_env(&[("EDGEWIT_DATA_DIR", "/d"), (var, "/geo")]).unwrap();
    assert_eq!(
        given.ingest.geoip.database_path.as_deref(),
        Some(Path::new("/geo"))
    );
    let none = load_env(&[("EDGEWIT_DATA_DIR", "/d")]).unwrap();
    assert_eq!(none.ingest.geoip.database_path, None);
}
