//! Index definition files: reading a directory and applying it to a catalog (spec §6, ADR 0010).

use std::fs;

use rstest::{fixture, rstest};
use tempfile::TempDir;

use super::{Applied, Outcome, apply, read_dir};
use crate::{catalog::Catalog, error::ErrorKind, mapping::FieldType};

/// A definitions directory and a catalog, each in its own temp dir.
struct Setup {
    defs: TempDir,
    data: TempDir,
    catalog: Catalog,
}

impl Setup {
    fn write(&self, file: &str, body: &str) {
        fs::write(self.defs.path().join(file), body).expect("write definition");
    }

    fn apply(&self) -> Result<Vec<Applied>, String> {
        let definitions = read_dir(self.defs.path()).map_err(|err| err.to_string())?;
        apply(&self.catalog, &definitions).map_err(|err| err.to_string())
    }

    /// The catalog as the next start opens it.
    fn reopen(self) -> Self {
        let catalog = Catalog::open(self.data.path()).expect("reopen catalog");
        Self { catalog, ..self }
    }
}

#[fixture]
fn setup() -> Setup {
    let data = tempfile::tempdir().expect("data dir");
    let catalog = Catalog::open(data.path()).expect("open catalog");
    Setup {
        defs: tempfile::tempdir().expect("definitions dir"),
        data,
        catalog,
    }
}

const LOGS: &str = r#"{"settings": {"refresh_interval": "5s"}, "mappings": {"properties": {"level": {"type": "keyword"}}}}"#;

fn outcomes(applied: &[Applied]) -> Vec<(&str, Outcome)> {
    applied
        .iter()
        .map(|applied| (applied.name.as_str(), applied.outcome))
        .collect()
}

#[rstest]
fn a_missing_index_is_created_with_the_files_settings_and_mappings(setup: Setup) {
    setup.write("logs.json", LOGS);
    setup.write("metrics.json", "{}");

    let applied = setup.apply().expect("apply");

    assert_eq!(
        outcomes(&applied),
        [("logs", Outcome::Created), ("metrics", Outcome::Created)]
    );
    let logs = setup.catalog.get("logs").expect("logs exists");
    assert_eq!(logs.settings.refresh_interval.as_deref(), Some("5s"));
    assert_eq!(logs.mappings.properties["level"], FieldType::Keyword);
}

#[rstest]
fn a_second_start_with_the_same_files_changes_nothing(setup: Setup) {
    setup.write("logs.json", LOGS);
    setup.apply().expect("first apply");
    let before = setup.catalog.get("logs");
    let setup = setup.reopen();

    let applied = setup.apply().expect("second apply");

    assert_eq!(outcomes(&applied), [("logs", Outcome::Unchanged)]);
    assert!(!applied[0].settings_ignored);
    assert_eq!(setup.catalog.get("logs"), before);
}

#[rstest]
fn an_added_field_is_applied_to_the_existing_index(setup: Setup) {
    setup.write("logs.json", LOGS);
    setup.apply().expect("first apply");
    let uuid = setup.catalog.get("logs").expect("logs").uuid;
    setup.write(
        "logs.json",
        r#"{"settings": {"refresh_interval": "5s"}, "mappings": {"properties": {"level": {"type": "keyword"}, "code": {"type": "long"}}}}"#,
    );
    let setup = setup.reopen();

    let applied = setup.apply().expect("second apply");

    assert_eq!(outcomes(&applied), [("logs", Outcome::Updated)]);
    let logs = setup.catalog.get("logs").expect("logs");
    assert_eq!(logs.uuid, uuid, "the index was recreated");
    assert_eq!(logs.mappings.properties["code"], FieldType::Long);
}

#[rstest]
fn changed_settings_of_an_existing_index_are_reported_and_not_applied(setup: Setup) {
    setup.write("logs.json", LOGS);
    setup.apply().expect("first apply");
    setup.write(
        "logs.json",
        r#"{"settings": {"refresh_interval": "1s"}, "mappings": {"properties": {"level": {"type": "keyword"}}}}"#,
    );

    let applied = setup.apply().expect("second apply");

    assert!(applied[0].settings_ignored);
    let logs = setup.catalog.get("logs").expect("logs");
    assert_eq!(logs.settings.refresh_interval.as_deref(), Some("5s"));
}

#[rstest]
fn a_changed_field_type_fails_and_names_the_file_and_field(setup: Setup) {
    setup.write("logs.json", LOGS);
    setup.apply().expect("first apply");
    setup.write(
        "logs.json",
        r#"{"mappings": {"properties": {"level": {"type": "long"}}}}"#,
    );

    let err = setup.apply().expect_err("a type change is refused");

    assert!(err.contains("logs.json"), "{err}");
    assert!(err.contains("[level]"), "{err}");
    let logs = setup.catalog.get("logs").expect("logs");
    assert_eq!(logs.mappings.properties["level"], FieldType::Keyword);
}

#[rstest]
#[case::invalid_name("Logs.json", "{}", "must be lowercase")]
#[case::invalid_json("logs.json", "{", "Failed to parse content to map")]
#[case::refused_body("logs.json", r#"{"mappings": {"dynamic": "runtime"}}"#, "dynamic")]
fn a_bad_file_fails_and_names_it(
    setup: Setup,
    #[case] file: &str,
    #[case] body: &str,
    #[case] reason: &str,
) {
    setup.write(file, body);

    let err = setup.apply().expect_err("a bad file is refused");

    assert!(err.contains(file), "{err}");
    assert!(err.contains(reason), "{err}");
    assert_eq!(setup.catalog.count(), 0);
}

#[rstest]
fn files_other_than_json_are_skipped(setup: Setup) {
    setup.write("README.md", "not a definition");
    setup.write("logs.json.bak", "{");

    assert_eq!(setup.apply().expect("apply"), []);
}

#[test]
fn a_missing_directory_fails_and_names_it() {
    let err = read_dir(std::path::Path::new("/nonexistent/edgewit-defs")).expect_err("missing dir");

    assert!(
        err.to_string().contains("/nonexistent/edgewit-defs"),
        "{err}"
    );
}

#[rstest]
#[case::by_name("logs")]
#[case::by_wildcard("*")]
fn a_defined_index_cannot_be_deleted(setup: Setup, #[case] expr: &str) {
    setup.write("logs.json", LOGS);
    setup.apply().expect("apply");

    let err = setup
        .catalog
        .delete_resolved(expr)
        .expect_err("a defined index is protected");

    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(
        err.reason,
        "index [logs] is defined by a file in index_definitions_dir and cannot be deleted"
    );
    assert!(setup.catalog.get("logs").is_some());
    let err = setup
        .catalog
        .delete(&["logs".to_owned()])
        .expect_err("also by exact names");
    assert_eq!(err.kind, ErrorKind::IllegalArgumentException);
}

#[rstest]
fn a_source_that_the_file_adds_is_applied_to_the_existing_index(setup: Setup) {
    setup.write("logs.json", "{}");
    setup.apply().expect("first apply");
    let left_out = r#"{"mappings": {"_source": {"excludes": ["secret"]}}}"#;
    setup.write("logs.json", left_out);
    let setup = setup.reopen();

    let applied = setup.apply().expect("second apply");

    assert_eq!(outcomes(&applied), [("logs", Outcome::Updated)]);
    let logs = setup.catalog.get("logs").expect("logs");
    assert_eq!(logs.mappings.source.excludes, ["secret"]);
}
