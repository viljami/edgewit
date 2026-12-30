use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{engine::index_from, error::told::told, settings::Update};

const TYPE: &str = "index.ingestion_source.type";
const RESET: &str = "index.ingestion_source.pointer.init.reset";
const RESET_VALUE: &str = "index.ingestion_source.pointer.init.reset.value";
const MAPPER: &str = "index.ingestion_source.mapper_type";
const ID_FIELD: &str = "index.ingestion_source.mapper_settings.id_field";

/// A sequence number of Kinesis.
const SEQUENCE: &str = "49590338271490256608559692538361571095921575989136588898";

/// The settings of an index that reads a stream, with `more`.
fn body(more: &Value) -> Value {
    let mut settings = json!({TYPE: "kafka", "index.replication.type": "SEGMENT"});
    let more = more.as_object().unwrap().clone();
    settings.as_object_mut().unwrap().extend(more);
    settings
}

fn parsed(more: &Value) -> Ingestion {
    IndexSettings::parse(&body(more)).unwrap().ingestion
}

/// What OpenSearch 3.10.1 says to a new index with these settings: nothing, or the error with its causes.
fn refusal(settings: &Value) -> String {
    let body = json!({"settings": settings}).to_string();
    index_from("i", body.as_bytes()).map_or_else(|err| told(&err), |_| String::new())
}

#[rstest]
#[case::reset(
    RESET,
    "nowhere",
    "Invalid value for index.ingestion_source.pointer.init.reset [nowhere]"
)]
#[case::negative_batch(
    "index.ingestion_source.poll.max_batch_size",
    "-1",
    "Failed to parse value [-1] for setting [index.ingestion_source.poll.max_batch_size] must be >= 0"
)]
#[case::negative_timeout(
    "index.ingestion_source.poll.timeout",
    "-1",
    "Failed to parse value [-1] for setting [index.ingestion_source.poll.timeout] must be >= 0"
)]
#[case::no_thread(
    "index.ingestion_source.num_processor_threads",
    "0",
    "Failed to parse value [0] for setting [index.ingestion_source.num_processor_threads] must be >= 1"
)]
#[case::no_queue(
    "index.ingestion_source.internal_queue_size",
    "0",
    "Failed to parse value [0] for setting [index.ingestion_source.internal_queue_size] must be >= 1"
)]
#[case::long_queue(
    "index.ingestion_source.internal_queue_size",
    "100001",
    "Failed to parse value [100001] for setting [index.ingestion_source.internal_queue_size] must be <= 100000"
)]
#[case::mapper(
    MAPPER,
    "x",
    "Unknown ingestion mapper type: x. Valid values are: default, raw_payload, field_mapping"
)]
#[case::all_active(
    "index.ingestion_source.all_active",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::source(TYPE, "nope", "No factory found for ingestion source type [NOPE]")]
#[case::reset_without_value(
    RESET,
    "reset_by_offset",
    "Setting index.ingestion_source.pointer.init.reset.value should be set when resetting consumer position"
)]
#[case::replication(
    "index.replication.type",
    "DOCUMENT",
    "Replication type DOCUMENT is not supported in pull-based ingestion when index.ingestion_source.all_active is not \
     enabled"
)]
#[case::decoder(
    "index.ingestion_source.decoder_type",
    "x",
    "No ingestion payload decoder registered for type [x]. Available types: [xcontent]"
)]
#[case::decoder_setting(
    "index.ingestion_source.decoder_settings.x",
    "1",
    "The [xcontent] decoder does not accept decoder_settings, but found: [x]"
)]
#[case::mapper_setting(
    ID_FIELD,
    "id",
    "mapper_settings are not supported for mapper_type [default]"
)]
fn refused(#[case] key: &str, #[case] value: &str, #[case] reason: &str) {
    let refused = refusal(&body(&json!({key: value})));
    assert_eq!(refused, format!("illegal_argument_exception {reason}"));
}

#[test]
fn an_unknown_error_strategy_is_refused_with_its_cause() {
    let refused = refusal(&body(
        &json!({"index.ingestion_source.error_strategy": "skip"}),
    ));
    assert!(
        refused.contains("Invalid ingestion errorStrategy: skip"),
        "{refused}"
    );
    assert!(refused.contains("ErrorStrategy.SKIP"), "{refused}");
}

#[rstest]
#[case::unknown(
    &json!({"x": "1"}),
    "unknown mapper_settings key [x] for mapper_type [field_mapping]. Valid keys are: \
     [op_type_field.create_value, op_type_field, id_field, op_type_field.delete_value, version_field]"
)]
#[case::value_without_field(
    &json!({"op_type_field.delete_value": "d"}),
    "op_type_field.delete_value or op_type_field.create_value requires op_type_field to be configured"
)]
#[case::create_value_without_field(
    &json!({"op_type_field.create_value": "c"}),
    "op_type_field.delete_value or op_type_field.create_value requires op_type_field to be configured"
)]
#[case::one_value_for_both(
    &json!({"op_type_field": "o", "op_type_field.create_value": "c", "op_type_field.delete_value": "c"}),
    "op_type_field.delete_value [c] and op_type_field.create_value [c] cannot be the same"
)]
fn mapper_settings_are_checked_together(#[case] settings: &Value, #[case] reason: &str) {
    let mut given = json!({MAPPER: "field_mapping"});
    for (name, value) in settings.as_object().unwrap() {
        given[format!("index.ingestion_source.mapper_settings.{name}")] = value.clone();
    }
    assert_eq!(
        refusal(&body(&given)),
        format!("illegal_argument_exception {reason}")
    );
}

#[rstest]
#[case::plain(&json!({}))]
#[case::longest_queue(&json!({"index.ingestion_source.internal_queue_size": "100000"}))]
#[case::no_batch(&json!({"index.ingestion_source.poll.max_batch_size": "0"}))]
#[case::other_values(&json!({
    MAPPER: "field_mapping",
    "index.ingestion_source.mapper_settings.op_type_field": "o",
    "index.ingestion_source.mapper_settings.op_type_field.create_value": "c",
    "index.ingestion_source.mapper_settings.op_type_field.delete_value": "d",
}))]
#[case::plaintext(&json!({
    "index.ingestion_source.param.security.protocol": "PLAINTEXT",
    "index.ingestion_source.param.isolation.level": "read_uncommitted",
    "index.ingestion_source.param.fetch.min.bytes": "1",
}))]
fn taken(#[case] more: &Value) {
    assert_eq!(refusal(&body(more)), "");
}

#[test]
fn all_active_takes_document_replication() {
    let mut settings = body(&json!({"index.ingestion_source.all_active": "true"}));
    assert!(refusal(&settings).contains("Replication type SEGMENT is not supported"));
    settings["index.replication.type"] = json!("DOCUMENT");
    assert_eq!(refusal(&settings), "");
}

#[test]
fn settings_without_a_source_are_not_checked_for_one() {
    let given = json!({"index.ingestion_source.decoder_type": "x", TYPE: "none"});
    assert_eq!(refusal(&given), "");
    assert!(!IndexSettings::parse(&given).unwrap().ingestion.is_on());
}

#[test]
fn an_unknown_setting_is_refused() {
    for name in ["nope", "param.", "param"] {
        let refused = refusal(&json!({format!("index.ingestion_source.{name}"): "1"}));
        assert!(refused.contains("unknown setting"), "{name}: {refused}");
    }
}

#[rstest]
#[case::by_default(&json!({}), Start::Latest)]
#[case::earliest(&json!({RESET: "Earliest"}), Start::Earliest)]
#[case::latest(&json!({RESET: "latest"}), Start::Latest)]
#[case::offset(&json!({RESET: "reset_by_offset", RESET_VALUE: "7"}), Start::Offset("7".to_owned()))]
#[case::sequence_number(
    &json!({"index.ingestion_source.type": "Kinesis", RESET: "reset_by_offset", RESET_VALUE: SEQUENCE}),
    Start::Offset(SEQUENCE.to_owned())
)]
#[case::time(&json!({RESET: "RESET_BY_TIMESTAMP", RESET_VALUE: "9"}), Start::Time(9))]
fn starts(#[case] more: &Value, #[case] expected: Start) {
    assert_eq!(parsed(more).start(), Ok(expected));
}

#[rstest]
#[case::offset("kafka", "7", true)]
#[case::offset_too_large("kafka", SEQUENCE, false)]
#[case::sequence_number("KINESIS", SEQUENCE, true)]
#[case::word("kinesis", "7a", false)]
#[case::nothing("kinesis", "", false)]
#[case::longest("kinesis", &"9".repeat(129), true)]
#[case::too_long("kinesis", &"9".repeat(130), false)]
fn numbers_of_messages(#[case] kind: &str, #[case] number: &str, #[case] expected: bool) {
    let ingestion = parsed(&json!({"index.ingestion_source.type": kind}));
    assert_eq!(ingestion.is_number(number), expected);
}

#[test]
fn a_start_that_is_no_number_is_refused_when_it_is_read() {
    let ingestion = parsed(&json!({RESET: "reset_by_offset", RESET_VALUE: "x"}));
    assert_eq!(ingestion.start(), Err(IndexError::number_format("x")));
}

#[test]
fn reads_as_told() {
    let ingestion = parsed(&json!({
        "index.ingestion_source.error_strategy": "Block",
        "index.ingestion_source.poll.max_batch_size": "7",
        "index.ingestion_source.poll.timeout": "20",
        "index.ingestion_source.param.topic": "logs",
        MAPPER: "field_mapping",
        ID_FIELD: "key",
    }));
    assert!(ingestion.is_on());
    assert_eq!(ingestion.on_error().as_str(), "BLOCK");
    assert_eq!(ingestion.batch(), 7);
    assert_eq!(ingestion.poll_timeout(), Duration::from_millis(20));
    assert_eq!(ingestion.param("topic"), Some("logs"));
    assert_eq!(ingestion.param("x"), None);
    assert_eq!(ingestion.mapper(), "field_mapping");
    assert_eq!(ingestion.mapper_setting(check::ID_FIELD), Some("key"));
}

#[test]
fn reads_by_the_defaults() {
    let ingestion = Ingestion::default();
    assert!(!ingestion.is_on());
    assert!(ingestion.is_empty());
    assert_eq!(ingestion.on_error().as_str(), "DROP");
    assert_eq!(ingestion.batch(), 1000);
    assert_eq!(ingestion.poll_timeout(), Duration::from_secs(1));
    assert_eq!(ingestion.mapper(), "default");
    let none = parsed(&json!({"index.ingestion_source.poll.max_batch_size": "0"}));
    assert_eq!(none.batch(), 1);
}

#[test]
fn settings_are_shown_nested_as_given() {
    let given = body(&json!({
        RESET: "reset_by_offset",
        RESET_VALUE: "5",
        "index.ingestion_source.param.topic": "logs",
    }));
    let meta = index_from("i", json!({"settings": given}).to_string().as_bytes()).unwrap();
    let shown = crate::render::index(&meta);
    assert_eq!(
        shown["settings"]["index"]["ingestion_source"],
        json!({
            "type": "kafka",
            "pointer": {"init": {"reset": "reset_by_offset", "reset.value": "5"}},
            "param": {"topic": "logs"},
        })
    );
}

/// What a change of the setting `key` says on an open and on a closed index.
fn changed(key: &str, value: &str) -> [String; 2] {
    let body = json!({"settings": body(&json!({}))}).to_string();
    let meta = index_from("i", body.as_bytes()).unwrap();
    let update = Update::from_body(&serde_json::to_vec(&json!({key: value})).unwrap()).unwrap();
    [false, true].map(|closed| {
        let mut meta = meta.clone();
        meta.closed = closed;
        let changed = meta.update_settings(&update);
        changed.map_or_else(|error| error.reason, |()| String::new())
    })
}

#[rstest]
#[case::strategy("error_strategy", "block")]
#[case::batch("poll.max_batch_size", "5")]
#[case::timeout("poll.timeout", "5")]
#[case::param("param.topic", "other")]
fn some_change_at_any_time(#[case] name: &str, #[case] value: &str) {
    let changed = changed(&format!("index.ingestion_source.{name}"), value);
    assert_eq!(changed, ["", ""]);
}

#[test]
fn the_source_changes_while_the_index_is_closed() {
    let [open, closed] = changed(TYPE, "none");
    assert!(
        open.starts_with("Can't update non dynamic settings"),
        "{open}"
    );
    assert_eq!(closed, "");
    let [_, unknown] = changed(TYPE, "nope");
    assert_eq!(unknown, "No factory found for ingestion source type [NOPE]");
}

#[test]
fn others_stay() {
    let [open, closed] = changed(MAPPER, "raw_payload");
    assert!(
        open.starts_with("Can't update non dynamic settings"),
        "{open}"
    );
    assert_eq!(
        closed,
        "final i setting [index.ingestion_source.mapper_type], not updateable"
    );
}

#[rstest]
#[case::write(
    Level::Write,
    "push-based indexing is not supported in ingestion engine, use streaming source instead"
)]
#[case::delete(
    Level::Delete,
    "push-based deletion is not supported in ingestion engine, use streaming source instead"
)]
fn clients_write_nothing(#[case] level: Level, #[case] reason: &str) {
    let mut settings = IndexSettings::parse(&body(&json!({}))).unwrap();
    let refused = settings.allow_client("i", level).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IngestionEngineException);
    assert_eq!(refused.reason, reason);
    assert_eq!(settings.allow("i", level), Ok(()));
    settings.read_only_allow_delete = level == Level::Write;
    let is_blocked =
        settings.allow_client("i", level).unwrap_err().kind == ErrorKind::ClusterBlockException;
    assert_eq!(is_blocked, level == Level::Write);
    assert_eq!(IndexSettings::default().allow_client("i", level), Ok(()));
}

#[test]
fn an_index_keeps_what_it_reads() {
    let settings = IndexSettings::parse(&body(&json!({RESET: "earliest"}))).unwrap();
    let kept = serde_json::to_string(&settings).unwrap();
    let read: IndexSettings = serde_json::from_str(&kept).unwrap();
    assert!(read.ingestion.is_on());
    assert_eq!(read.ingestion, settings.ingestion);
}

#[test]
fn an_index_told_to_drop_a_failed_message_does() {
    let ingestion = parsed(&json!({"index.ingestion_source.error_strategy": "drop"}));
    assert_eq!(ingestion.on_error(), OnError::Drop);
}
