use std::{path::Path, sync::Arc};

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{catalog::Catalog, error::ErrorKind};

const LOGS: &str = "logs-app";
const FIRST: &str = ".ds-logs-app-000001";

/// An engine with the template `logs` over `body`, for the names `logs-*`.
fn engine(dir: &Path, body: &Value) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 15 << 20);
    let mut template = json!({"index_patterns": ["logs-*"]});
    template
        .as_object_mut()
        .unwrap()
        .extend(body.as_object().unwrap().clone());
    store(&engine, "logs", &template).unwrap();
    engine
}

fn store(engine: &Engine, name: &str, template: &Value) -> Result<(), IndexError> {
    let template = template::parse(name, template.to_string().as_bytes())?;
    engine.put_template(name, template, false)
}

fn create(engine: &Engine) {
    let first = engine.new_data_stream(LOGS).unwrap();
    engine.create_index(&first).unwrap();
}

#[rstest]
#[case::by_default(json!({}), "@timestamp")]
#[case::of_the_template(json!({"timestamp_field": {"name": "event.at"}}), "event.at")]
fn the_template_describes_the_first_backing_index(#[case] data_stream: Value, #[case] field: &str) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(
        dir.path(),
        &json!({"data_stream": data_stream, "template": {"settings": {"number_of_shards": 2}}}),
    );

    create(&engine);

    let meta = engine.catalog().get(FIRST).unwrap();
    assert_eq!(meta.stream(), Some(LOGS));
    assert_eq!(meta.settings.number_of_shards, 2);
    assert!(meta.settings.hidden());
    assert!(matches!(
        fields::lookup(&meta.mappings, field),
        Some(FieldType::Date(_))
    ));
}

#[rstest]
#[case::exists(LOGS, ErrorKind::ResourceAlreadyExistsException)]
#[case::uppercase("logs-A", ErrorKind::IllegalArgumentException)]
#[case::no_template("other", ErrorKind::IllegalArgumentException)]
fn some_streams_cannot_be_created(#[case] name: &str, #[case] kind: ErrorKind) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), &json!({"data_stream": {}}));
    create(&engine);

    assert_eq!(engine.new_data_stream(name).unwrap_err().kind, kind);
}

#[test]
fn a_write_to_a_missing_name_creates_a_stream_only_when_its_template_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), &json!({"data_stream": {}}));

    let stream = engine.new_for_write(LOGS, b"{}").unwrap();
    let index = engine.new_for_write("other", b"{}").unwrap();

    assert_eq!((stream.name.as_str(), stream.stream()), (FIRST, Some(LOGS)));
    assert_eq!((index.name.as_str(), index.stream()), ("other", None));
    assert!(engine.new_index(LOGS, b"{}").is_err());
}

#[test]
fn a_stream_survives_a_restart_and_goes_with_its_documents() {
    let dir = tempfile::tempdir().unwrap();
    create(&engine(dir.path(), &json!({"data_stream": {}})));

    let engine = engine(dir.path(), &json!({"data_stream": {}}));
    let uuid = engine.catalog().get(FIRST).unwrap().uuid;
    let streams = engine.catalog().streams(Some("logs-*")).unwrap();
    assert_eq!(
        (streams[0].name.as_str(), streams[0].generation()),
        (LOGS, 1)
    );

    engine.delete_streams(LOGS).unwrap();

    assert_eq!(engine.catalog().get(FIRST), None);
    assert!(!dir.path().join("indices").join(uuid).exists());
}

#[test]
fn a_stream_keeps_its_template() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), &json!({"data_stream": {}}));
    create(&engine);

    let refused = [
        engine.delete_template("logs"),
        store(&engine, "logs", &json!({"index_patterns": ["logs-*"]})),
        store(
            &engine,
            "logs",
            &json!({"index_patterns": ["else-*"], "data_stream": {}}),
        ),
    ];
    for refusal in refused {
        assert_eq!(
            refusal.unwrap_err().kind,
            ErrorKind::IllegalArgumentException
        );
    }

    engine.delete_streams(LOGS).unwrap();
    engine.delete_template("logs").unwrap();
}

#[test]
fn a_rollover_adds_the_backing_index_the_template_describes_now() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path(), &json!({"data_stream": {}}));
    create(&engine);
    let two_shards = json!({"index_patterns": ["logs-*"], "data_stream": {},
        "template": {"settings": {"number_of_shards": 2}}});
    store(&engine, "logs", &two_shards).unwrap();
    let stale = engine
        .next_backing(&engine.catalog().stream(LOGS).unwrap())
        .unwrap();

    let request = crate::rollover::Request::default();
    let outcome = crate::rollover::run(&engine, LOGS, None, &request, false, 0).unwrap();

    assert_eq!(outcome.new_index, ".ds-logs-app-000002");
    assert_eq!(
        engine.catalog().write_index(LOGS).unwrap(),
        outcome.new_index
    );
    let next = engine.catalog().get(&outcome.new_index).unwrap();
    assert_eq!(next.settings.number_of_shards, 2);
    let late = engine.catalog().extend_stream(FIRST, stale);
    assert_eq!(late.unwrap_err().kind, ErrorKind::IllegalArgumentException);
}
