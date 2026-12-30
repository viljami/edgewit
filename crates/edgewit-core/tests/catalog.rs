//! Durable index metadata in `data_dir` (spec §3 D2, §4 v0.6, ADR 0005): every change survives a reopen, and a
//! `catalog.json.tmp` left by a crash never wins over the committed catalog.

use std::{fs, path::Path};

use edgewit_core::{
    catalog::{Catalog, IndexMeta},
    mapping::Mappings,
    settings::IndexSettings,
};
use rstest::{fixture, rstest};
use tempfile::TempDir;

#[fixture]
fn data_dir() -> TempDir {
    tempfile::tempdir().expect("create temp data_dir")
}

/// Metadata as a caller would build it. Built twice from the same name, it gives equal values, so a test can
/// compare what it stored with what a reopened catalog returns.
fn meta(name: &str, uuid: &str, creation_date: u32) -> IndexMeta {
    IndexMeta {
        data_stream: None,
        name: name.into(),
        uuid: uuid.into(),
        creation_date: creation_date.into(),
        settings: IndexSettings::default(),
        mappings: Mappings::default(),
        aliases: std::collections::BTreeMap::new(),
        closed: false,
        shown_fields: None,
        masked_fields: None,
        shown_documents: None,
        ingestion_paused: false,
        ingestion_resumed: edgewit_core::ingestion::Resumed::default(),
        scripts: edgewit_core::scripts::Shelf::default(),
    }
}

fn logs() -> IndexMeta {
    meta("logs", "bG9nc19pbmRleF91dWlkXzE", 1_700_000)
}

fn metrics() -> IndexMeta {
    meta("metrics", "bWV0cmljc19pbmRleF91dWlk", 1_700_123)
}

fn open(dir: &Path) -> Catalog {
    Catalog::open(dir).unwrap_or_else(|err| panic!("open catalog in {}: {err}", dir.display()))
}

fn assert_same_meta(actual: &IndexMeta, expected: &IndexMeta) {
    assert_eq!(actual.name, expected.name);
    assert_eq!(actual.uuid, expected.uuid, "uuid of {}", expected.name);
    assert_eq!(
        actual.creation_date, expected.creation_date,
        "creation_date of {}",
        expected.name
    );
}

fn assert_lists(catalog: &Catalog, expected: &[IndexMeta]) {
    let listed = catalog.list();
    let names: Vec<&str> = listed.iter().map(|meta| meta.name.as_str()).collect();
    let expected_names: Vec<&str> = expected.iter().map(|meta| meta.name.as_str()).collect();
    assert_eq!(names, expected_names);
    for (actual, expected) in listed.iter().zip(expected) {
        assert_same_meta(actual, expected);
    }
}

#[rstest]
fn t040_ac33_created_indices_survive_reopen_and_delete_survives_reopen(data_dir: TempDir) {
    let catalog = open(data_dir.path());
    catalog.create(metrics()).expect("create metrics");
    catalog.create(logs()).expect("create logs");
    drop(catalog);

    let reopened = open(data_dir.path());
    assert_lists(&reopened, &[logs(), metrics()]);

    reopened.delete(&["logs".to_owned()]).expect("delete logs");
    drop(reopened);

    let reopened = open(data_dir.path());
    assert_lists(&reopened, &[metrics()]);
    assert!(reopened.get("logs").is_none(), "deleted index came back");
}

#[rstest]
fn t040_ac33_open_creates_a_missing_data_dir(data_dir: TempDir) {
    let missing = data_dir.path().join("nested").join("data");

    let catalog = open(&missing);

    assert!(missing.is_dir(), "{} was not created", missing.display());
    assert!(catalog.list().is_empty());
}

/// A committed catalog holding `logs`, plus the garbage a crash in the middle of the next write leaves behind.
#[fixture]
fn data_dir_after_crash(data_dir: TempDir) -> TempDir {
    open(data_dir.path()).create(logs()).expect("create logs");
    fs::write(
        data_dir.path().join("catalog.json.tmp"),
        b"{\"indices\": [{\"name\": \"half-writ\x00\xff",
    )
    .expect("write leftover catalog.json.tmp");
    data_dir
}

#[rstest]
fn t040_ac34_leftover_tmp_is_ignored_and_duplicate_create_changes_nothing(
    data_dir_after_crash: TempDir,
) {
    let dir = data_dir_after_crash.path();
    let catalog = open(dir);
    assert_lists(&catalog, &[logs()]);
    let committed = fs::read(dir.join("catalog.json")).expect("read committed catalog.json");

    let err = catalog
        .create(meta("logs", "b3RoZXJfdXVpZF9mb3JfbG9ncw", 1_800_000))
        .expect_err("creating an existing index must fail");

    let kind = format!("{:?}", err.kind).replace('_', "").to_lowercase();
    assert!(
        kind.contains("resourcealreadyexists"),
        "kind should be resource_already_exists_exception, was {:?}",
        err.kind
    );
    assert_eq!(err.index.as_deref(), Some("logs"));
    assert_lists(&catalog, &[logs()]);
    assert_eq!(
        fs::read(dir.join("catalog.json")).expect("read catalog.json"),
        committed,
        "a failed create rewrote catalog.json"
    );
    drop(catalog);
    assert_lists(&open(dir), &[logs()]);
}
