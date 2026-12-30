use rstest::rstest;
use serde_json::json;

use super::*;
use crate::{engine::index_from, if_version::IfVersion};

/// An index that reads the topic `logs`, whose mapper is told `settings`.
fn index(settings: &Value) -> IndexMeta {
    let mut all = json!({
        "index.ingestion_source.type": "kafka",
        "index.ingestion_source.param.topic": "logs",
        "index.replication.type": "SEGMENT",
    });
    for (name, value) in settings.as_object().unwrap() {
        all[format!("index.ingestion_source.{name}")] = value.clone();
    }
    index_from("i", json!({"settings": all}).to_string().as_bytes()).unwrap()
}

fn message(payload: &str) -> Message<'_> {
    Message {
        shard: 1,
        number: "7",
        timestamp: 1000,
        payload: Some(payload.as_bytes()),
    }
}

/// The action, the id and the source of the write that `payload` asks for.
fn told(index: &IndexMeta, payload: &str) -> Result<(Action, String, Payload), Fault> {
    let operation = read(index, &message(payload))?;
    Ok((operation.action, operation.id.unwrap(), operation.payload))
}

fn source(source: &str) -> Payload {
    Payload::Source(source.to_owned())
}

/// What kind of fault it is, and what it says.
fn fault(index: &IndexMeta, payload: &str) -> (&'static str, String) {
    match read(index, &message(payload)).unwrap_err() {
        Fault::Unreadable(error) => ("unreadable", error.reason),
        Fault::Invalid(error) => ("invalid", error.reason),
        Fault::Refused(error) => ("refused", error.reason),
        Fault::Nameless => ("nameless", String::new()),
    }
}

/// The condition that a document is older than `version`.
fn older_than(version: i64) -> IfMatch {
    let mut condition = IfVersion::default();
    condition.set_version(version);
    condition.set_type("external").unwrap();
    IfMatch::at(condition)
}

#[rstest]
#[case::index(
    r#"{"_id": "1", "_source": {"b": 1, "a": 2}}"#,
    Action::Index,
    source(r#"{"b": 1, "a": 2}"#)
)]
#[case::named(
    r#"{"_id": "1", "_op_type": "INDEX", "_source": {}}"#,
    Action::Index,
    source("{}")
)]
#[case::create(
    r#"{"_id": "1", "_op_type": "create", "_source": {}}"#,
    Action::Create,
    source("{}")
)]
#[case::delete(r#"{"_id": "1", "_op_type": "delete"}"#, Action::Delete, Payload::None)]
#[case::delete_with_source(
    r#"{"_id": "1", "_op_type": "delete", "_source": {}}"#,
    Action::Delete,
    Payload::None
)]
#[case::only_the_first(
    r#"{"_id": "1", "_source": {}} {"_id": "2"}"#,
    Action::Index,
    source("{}")
)]
fn an_envelope_says_what_to_write(
    #[case] payload: &str,
    #[case] action: Action,
    #[case] written: Payload,
) {
    let told = told(&index(&json!({})), payload);
    assert_eq!(told, Ok((action, "1".to_owned(), written)));
}

#[test]
fn a_write_goes_to_the_index_and_to_no_other_place() {
    let operation = read(
        &index(&json!({})),
        &message(r#"{"_id": "1", "_source": {}}"#),
    )
    .unwrap();
    assert_eq!(operation.index, "i");
    assert_eq!(operation.routing, None);
    assert_eq!(operation.if_match, IfMatch::default());
}

#[rstest]
#[case::no_json("x", "unreadable")]
#[case::nothing("", "unreadable")]
#[case::list("[]", "unreadable")]
#[case::no_source(r#"{"_id": "1"}"#, "invalid")]
#[case::text_for_source(r#"{"_id": "1", "_source": "x"}"#, "invalid")]
#[case::number_for_action(r#"{"_id": "1", "_op_type": 1, "_source": {}}"#, "invalid")]
#[case::update(r#"{"_id": "1", "_op_type": "update", "_source": {}}"#, "invalid")]
#[case::unknown_action(r#"{"_id": "1", "_op_type": "x", "_source": {}}"#, "refused")]
#[case::number_for_id(r#"{"_id": 1, "_source": {}}"#, "refused")]
#[case::number_for_version(r#"{"_id": "1", "_version": 1, "_source": {}}"#, "refused")]
#[case::version_of_letters(r#"{"_id": "1", "_version": "x", "_source": {}}"#, "refused")]
#[case::nameless_delete(r#"{"_op_type": "delete"}"#, "nameless")]
fn an_envelope_that_cannot_be_followed(#[case] payload: &str, #[case] kind: &str) {
    assert_eq!(fault(&index(&json!({})), payload).0, kind);
}

#[test]
fn a_long_id_is_refused() {
    let payload = json!({"_id": "x".repeat(513), "_source": {}}).to_string();
    assert_eq!(fault(&index(&json!({})), &payload).0, "refused");
}

#[test]
fn a_message_without_payload_is_unreadable() {
    let message = Message {
        payload: None,
        ..message("")
    };
    let fault = read(&index(&json!({})), &message);
    assert!(matches!(fault, Err(Fault::Unreadable(_))));
}

#[test]
fn an_envelope_may_have_a_version() {
    let payload = r#"{"_id": "1", "_version": "5", "_source": {}}"#;
    let operation = read(&index(&json!({})), &message(payload)).unwrap();
    assert_eq!(operation.if_match, older_than(5));
}

#[test]
fn a_nameless_document_has_the_same_id_each_time_it_is_read() {
    let index = index(&json!({}));
    let first = message(r#"{"_source": {"a": 1}}"#);
    let id = |message: &Message<'_>| read(&index, message).unwrap().id.unwrap();
    assert_eq!(id(&first), id(&first));
    assert_eq!(id(&first).len(), 20);
    let others = [
        Message { shard: 2, ..first },
        Message {
            number: "8",
            ..first
        },
        Message {
            timestamp: 1001,
            ..first
        },
        message(r#"{"_source": {"a": 2}}"#),
    ];
    for other in others {
        assert_ne!(id(&other), id(&first), "{other:?}");
    }
    let mut other = index.clone();
    let topic = json!({"index.ingestion_source.param.topic": "other"});
    let update = crate::settings::Update::from_body(&serde_json::to_vec(&topic).unwrap()).unwrap();
    other.update_settings(&update).unwrap();
    assert_ne!(read(&other, &first).unwrap().id.unwrap(), id(&first));
}

#[test]
fn a_raw_message_is_the_document() {
    let index = index(&json!({"mapper_type": "raw_payload"}));
    let payload = r#"{"_id": "x", "a": 1}"#;
    let expected = (Action::Index, "1-7".to_owned(), source(payload));
    assert_eq!(told(&index, payload), Ok(expected));
    assert_eq!(fault(&index, "[1]").0, "unreadable");
}

/// A `field_mapping` with the fields `key`, `at` and `op`.
#[rstest::fixture]
fn mapped() -> IndexMeta {
    index(&json!({
        "mapper_type": "field_mapping",
        "mapper_settings.id_field": "key",
        "mapper_settings.version_field": "at",
        "mapper_settings.op_type_field": "op",
        "mapper_settings.op_type_field.delete_value": "d",
        "mapper_settings.op_type_field.create_value": "c",
    }))
}

#[rstest]
#[case::index(
    r#"{"key": " k ", "at": 3, "op": "x", "a": 1}"#,
    Action::Index,
    source(r#"{"a":1}"#)
)]
#[case::no_action(r#"{"key": "k", "at": "3"}"#, Action::Index, source("{}"))]
#[case::create(r#"{"key": "k", "at": 3, "op": "c"}"#, Action::Create, source("{}"))]
#[case::delete(
    r#"{"key": "k", "at": 3, "op": "d", "a": 1}"#,
    Action::Delete,
    Payload::None
)]
fn mapped_fields_say_what_to_write(
    mapped: IndexMeta,
    #[case] payload: &str,
    #[case] action: Action,
    #[case] written: Payload,
) {
    assert_eq!(
        told(&mapped, payload),
        Ok((action, "k".to_owned(), written))
    );
    let operation = read(&mapped, &message(payload)).unwrap();
    assert_eq!(operation.if_match, older_than(3));
}

#[rstest]
#[case::number("5", "5")]
#[case::boolean("true", "true")]
fn an_id_may_be_any_one_value(mapped: IndexMeta, #[case] value: &str, #[case] id: &str) {
    let payload = format!(r#"{{"key": {value}, "at": 3}}"#);
    assert_eq!(told(&mapped, &payload).unwrap().1, id);
}

#[rstest]
#[case::no_id(
    r#"{"at": 3}"#,
    "configured id_field [key] is missing from the message"
)]
#[case::no_version(
    r#"{"key": "k"}"#,
    "configured version_field [at] is missing from the message"
)]
#[case::empty_id(r#"{"key": " ", "at": 3}"#, "field [key] has an empty value")]
#[case::null(r#"{"key": null, "at": 3}"#, "field [key] has a null value")]
#[case::list(
    r#"{"key": [1], "at": 3}"#,
    "field [key] must be a scalar value (string, number, or boolean)"
)]
#[case::object(
    r#"{"key": {}, "at": 3}"#,
    "field [key] must be a scalar value (string, number, or boolean)"
)]
#[case::version(
    r#"{"key": "k", "at": "x"}"#,
    "version_field [at] must be a numeric value, but found: x"
)]
fn mapped_fields_that_cannot_be_read(
    mapped: IndexMeta,
    #[case] payload: &str,
    #[case] reason: &str,
) {
    assert_eq!(fault(&mapped, payload), ("unreadable", reason.to_owned()));
}

#[test]
fn fields_that_are_not_mapped_stay() {
    let index = index(&json!({"mapper_type": "field_mapping"}));
    let (action, id, written) = told(&index, r#"{"key": "k"}"#).unwrap();
    assert_eq!((action, written), (Action::Index, source(r#"{"key":"k"}"#)));
    assert_eq!(id.len(), 20);
}
