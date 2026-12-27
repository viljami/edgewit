use std::time::Duration;

use rstest::rstest;

use super::IndexSettings;
use crate::mapping::Skips;

#[rstest]
#[case(None, Some(Duration::from_secs(1)))]
#[case(Some("-1"), None)]
#[case(Some("0"), Some(Duration::ZERO))]
#[case(Some("500ms"), Some(Duration::from_millis(500)))]
#[case(Some("30s"), Some(Duration::from_secs(30)))]
#[case(Some("2m"), Some(Duration::from_mins(2)))]
#[case(Some("1h"), Some(Duration::from_hours(1)))]
#[case(Some("1d"), Some(Duration::from_hours(24)))]
#[case(Some("10micros"), Some(Duration::from_micros(10)))]
#[case(Some("10nanos"), Some(Duration::from_nanos(10)))]
#[case(Some("5 S"), Some(Duration::from_secs(5)))]
#[case(Some("5"), Some(Duration::from_secs(1)))]
#[case(Some("soon"), Some(Duration::from_secs(1)))]
fn refresh_every_reads_time_values(
    #[case] interval: Option<&str>,
    #[case] expected: Option<Duration>,
) {
    let settings = IndexSettings {
        refresh_interval: interval.map(str::to_owned),
        ..IndexSettings::default()
    };
    assert_eq!(settings.refresh_every(), expected);
}

fn parse(value: &serde_json::Value) -> Result<IndexSettings, crate::error::IndexError> {
    IndexSettings::parse(value)
}

#[rstest]
#[case::prefixed(serde_json::json!({"index.data.retention": "7"}), Some(7))]
#[case::nested(serde_json::json!({"index": {"data": {"retention": 7}}}), Some(7))]
#[case::plain(serde_json::json!({"data.retention": "3650"}), Some(3650))]
#[case::smallest(serde_json::json!({"data": {"retention": "1"}}), Some(1))]
#[case::null(serde_json::json!({"index.data.retention": null}), None)]
fn retention_is_a_whole_number_of_days(
    #[case] value: serde_json::Value,
    #[case] days: Option<u16>,
) {
    assert_eq!(parse(&value).unwrap().retention_days, days);
}

#[rstest]
#[case("0", "Data retention days must be between 1 and 3650")]
#[case("3651", "Data retention days must be between 1 and 3650")]
#[case("-3", "Data retention days must be between 1 and 3650")]
#[case("7d", "Data retention must be a valid integer representing days")]
#[case("1.5", "Data retention must be a valid integer representing days")]
#[case("", "Data retention must be a valid integer representing days")]
fn retention_out_of_range_or_not_an_integer_is_refused(#[case] value: &str, #[case] reason: &str) {
    let err = parse(&serde_json::json!({"index.data.retention": value})).unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert_eq!(err.reason, reason);
}

#[test]
fn timestamp_field_defaults_to_at_timestamp() {
    assert_eq!(IndexSettings::default().timestamp_field(), "@timestamp");
    let settings = parse(&serde_json::json!({"index": {"timestamp_field": "ts"}})).unwrap();
    assert_eq!(settings.timestamp_field.as_deref(), Some("ts"));
    assert_eq!(settings.timestamp_field(), "ts");
}

fn mappings(properties: &serde_json::Value) -> crate::mapping::Mappings {
    crate::mapping::Mappings::parse(&serde_json::json!({ "properties": properties })).unwrap()
}

#[rstest]
#[case::default_field(serde_json::json!({"data.retention": "7"}), serde_json::json!({"@timestamp": {"type": "date"}}))]
#[case::own_field(serde_json::json!({"data.retention": "7", "timestamp_field": "ts"}), serde_json::json!({"ts": {"type": "date", "format": "epoch_millis"}}))]
#[case::no_retention(serde_json::json!({"timestamp_field": "missing"}), serde_json::json!({}))]
#[case::object_field(
    serde_json::json!({"data.retention": "7", "timestamp_field": "t.date_histogram"}),
    serde_json::json!({"t": {"properties": {"date_histogram": {"type": "date"}}}})
)]
fn the_timestamp_field_is_a_date_when_retention_is_set(
    #[case] settings: serde_json::Value,
    #[case] properties: serde_json::Value,
) {
    parse(&settings)
        .unwrap()
        .check_mappings(&mappings(&properties))
        .unwrap();
}

#[rstest]
#[case::unmapped(serde_json::json!({}))]
#[case::keyword(serde_json::json!({"@timestamp": {"type": "keyword"}}))]
#[case::nested(serde_json::json!({"a": {"properties": {"@timestamp": {"type": "date"}}}}))]
fn retention_without_the_date_field_is_refused(#[case] properties: serde_json::Value) {
    let err = parse(&serde_json::json!({"data.retention": "7"}))
        .unwrap()
        .check_mappings(&mappings(&properties))
        .unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert_eq!(
        err.reason,
        "[index.data.retention] needs the timestamp field [@timestamp] (set by [index.timestamp_field]) mapped as a \
         date field"
    );
}

fn update(body: &str) -> Result<super::Update, crate::error::IndexError> {
    super::Update::from_body(body.as_bytes())
}

fn updated(
    settings: &IndexSettings,
    body: &str,
) -> Result<IndexSettings, crate::error::IndexError> {
    let mut settings = settings.clone();
    let mappings = mappings(&serde_json::json!({"@timestamp": {"type": "date"}}));
    settings.update(&update(body)?, "logs", "uuid1", &mappings, false)?;
    Ok(settings)
}

#[rstest]
#[case::nested(r#"{"index":{"refresh_interval":"5s"}}"#)]
#[case::wrapped(r#"{"settings":{"refresh_interval":"5s"}}"#)]
#[case::plain(r#"{"refresh_interval":"5s"}"#)]
#[case::prefixed(r#"{"index.refresh_interval":"5s"}"#)]
fn update_reads_every_form(#[case] body: &str) {
    let settings = updated(&IndexSettings::default(), body).unwrap();
    assert_eq!(settings.refresh_interval.as_deref(), Some("5s"));
}

#[test]
fn update_changes_only_what_it_names_and_null_resets() {
    let start = IndexSettings {
        number_of_replicas: 0,
        refresh_interval: Some("5s".to_owned()),
        retention_days: Some(30),
        ..IndexSettings::default()
    };
    let lowered = updated(&start, r#"{"index.data.retention":"7"}"#).unwrap();
    assert_eq!(
        lowered,
        IndexSettings {
            retention_days: Some(7),
            ..start.clone()
        }
    );
    let reset = updated(
        &start,
        r#"{"refresh_interval":null,"number_of_replicas":null,"data":{"retention":null}}"#,
    )
    .unwrap();
    assert_eq!(reset, IndexSettings::default());
}

#[rstest]
#[case(
    "",
    crate::error::ErrorKind::ParseException,
    "request body is required"
)]
#[case(
    "{}",
    crate::error::ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: no settings to update;"
)]
#[case(
    r#"{"settings":{}}"#,
    crate::error::ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: no settings to update;"
)]
#[case(
    "[1]",
    crate::error::ErrorKind::ActionRequestValidationException,
    "Validation Failed: 1: no settings to update;"
)]
#[case(
    r#"{"x":1}"#,
    crate::error::ErrorKind::SettingsException,
    "unknown setting [index.x] please check that any required plugins are installed, or check the breaking changes documentation for removed settings"
)]
#[case(
    r#"{"number_of_replicas":-1}"#,
    crate::error::ErrorKind::IllegalArgumentException,
    "Failed to parse value [-1] for setting [index.number_of_replicas] must be >= 0"
)]
#[case(
    r#"{"data.retention":"7d"}"#,
    crate::error::ErrorKind::IllegalArgumentException,
    "Data retention must be a valid integer representing days"
)]
fn update_bodies_opensearch_refuses(
    #[case] body: &str,
    #[case] kind: crate::error::ErrorKind,
    #[case] reason: &str,
) {
    let err = update(body).unwrap_err();
    assert_eq!((err.kind, err.reason.as_str()), (kind, reason));
}

#[rstest]
#[case(r#"{"index.number_of_shards":2}"#, "index.number_of_shards")]
#[case(r#"{"number_of_shards":1}"#, "index.number_of_shards")]
#[case(r#"{"timestamp_field":"ts"}"#, "index.timestamp_field")]
#[case(r#"{"replication.type":"SEGMENT"}"#, "index.replication.type")]
#[case(
    r#"{"similarity.default.type":"boolean"}"#,
    "index.similarity.default.type"
)]
#[case(r#"{"query_string.lenient":true}"#, "index.query_string.lenient")]
#[case(
    r#"{"query.parse.allow_unmapped_fields":true}"#,
    "index.query.parse.allow_unmapped_fields"
)]
fn update_refuses_settings_fixed_at_creation(#[case] body: &str, #[case] key: &str) {
    let err = updated(&IndexSettings::default(), body).unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert_eq!(
        err.reason,
        format!("Can't update non dynamic settings [[{key}]] for open indices [[logs/uuid1]]")
    );
}

#[test]
fn update_to_retention_needs_the_index_timestamp_field() {
    let mut settings = IndexSettings::default();
    let err = settings
        .update(
            &update(r#"{"data.retention":"7"}"#).unwrap(),
            "logs",
            "uuid1",
            &mappings(&serde_json::json!({})),
            false,
        )
        .unwrap_err();
    assert_eq!(err.kind, crate::error::ErrorKind::IllegalArgumentException);
    assert_eq!(
        err.reason,
        "[index.data.retention] needs the timestamp field [@timestamp] (set by [index.timestamp_field]) mapped as a \
         date field"
    );
}

#[rstest::rstest]
#[case::one_node("0-1", 0)]
#[case::to_all("1-all", 1)]
#[case::off("false", 2)]
fn auto_expand_replicas_applies_its_lower_bound(#[case] expand: &str, #[case] replicas: u32) {
    let settings = IndexSettings::parse(&serde_json::json!({
        "number_of_replicas": 2,
        "auto_expand_replicas": expand,
    }))
    .unwrap();
    assert_eq!(settings.auto_expand_replicas.as_deref(), Some(expand));
    assert_eq!(settings.number_of_replicas, replicas);
}

#[test]
fn auto_expand_replicas_refuses_what_is_not_a_range() {
    let err =
        IndexSettings::parse(&serde_json::json!({"auto_expand_replicas": "two"})).unwrap_err();
    assert_eq!(
        err.reason,
        "failed to parse [index.auto_expand_replicas] from value: [two] at index -1"
    );
}

#[test]
fn pipelines_are_settings_that_change_and_reset() {
    let start =
        IndexSettings::parse(&serde_json::json!({"index.default_pipeline": "logs"})).unwrap();
    assert_eq!(start.default_pipeline.as_deref(), Some("logs"));
    let changed = updated(
        &start,
        r#"{"index.final_pipeline":"last","index.default_pipeline":null}"#,
    )
    .unwrap();
    assert_eq!(changed.default_pipeline, None);
    assert_eq!(changed.final_pipeline.as_deref(), Some("last"));
}

#[rstest]
#[case::unset(serde_json::json!({}), Duration::from_mins(1))]
#[case::nested(serde_json::json!({"unassigned": {"node_left": {"delayed_timeout": "5m"}}}), Duration::from_mins(5))]
#[case::prefixed(serde_json::json!({"index.unassigned.node_left.delayed_timeout": "30s"}), Duration::from_secs(30))]
#[case::zero(serde_json::json!({"index.unassigned.node_left.delayed_timeout": "0"}), Duration::ZERO)]
fn delayed_timeout_is_a_time_value_one_minute_by_default(
    #[case] body: serde_json::Value,
    #[case] expected: Duration,
) {
    assert_eq!(parse(&body).unwrap().delayed_timeout(), expected);
}

#[rstest]
#[case::no_unit(
    "5",
    "failed to parse setting [index.unassigned.node_left.delayed_timeout] with value [5] as a time value: unit is \
     missing or unrecognized"
)]
#[case::word(
    "soon",
    "failed to parse setting [index.unassigned.node_left.delayed_timeout] with value [soon] as a time value: unit \
     is missing or unrecognized"
)]
#[case::minus_one(
    "-1",
    "failed to parse value [-1] for setting [index.unassigned.node_left.delayed_timeout], must be >= [0ms]"
)]
fn a_delayed_timeout_that_is_no_time_value_is_refused(#[case] value: &str, #[case] reason: &str) {
    let refused = parse(&serde_json::json!({"index.unassigned.node_left.delayed_timeout": value}))
        .unwrap_err();
    assert_eq!(
        refused.kind,
        crate::error::ErrorKind::IllegalArgumentException
    );
    assert_eq!(refused.reason, reason);
}

#[test]
fn delayed_timeout_may_change_on_an_open_index() {
    let changed = updated(
        &IndexSettings::default(),
        r#"{"index":{"unassigned":{"node_left":{"delayed_timeout":"10m"}}}}"#,
    )
    .unwrap();
    assert_eq!(changed.delayed_timeout(), Duration::from_mins(10));
}

#[rstest]
#[case::prefixed(serde_json::json!({"index.routing.allocation.exclude._name": "n1"}), &[("exclude._name", "n1")])]
#[case::nested(
    serde_json::json!({"index": {"routing": {"allocation": {"require": {"zone": "eu-1a"}}}}}),
    &[("require.zone", "eu-1a")]
)]
#[case::plain(serde_json::json!({"routing.allocation.include._host": "h1,h2"}), &[("include._host", "h1,h2")])]
fn allocation_filters_are_kept_by_group_and_attribute(
    #[case] value: serde_json::Value,
    #[case] expected: &[(&str, &str)],
) {
    let settings = parse(&value).unwrap();
    let kept: Vec<(&str, &str)> = settings
        .routing_allocation
        .iter()
        .map(|(key, value)| (key.as_str(), value.as_str()))
        .collect();
    assert_eq!(kept, expected);
}

#[rstest]
#[case::other_group("index.routing.allocation.prefer._name")]
#[case::no_attribute("index.routing.allocation.exclude.")]
fn other_routing_settings_are_unknown(#[case] key: &str) {
    let err = parse(&serde_json::json!({ key: "x" })).unwrap_err();
    assert_eq!(
        err.kind,
        crate::error::ErrorKind::SettingsException,
        "{}",
        err.reason
    );
}

#[test]
fn null_removes_an_allocation_filter() {
    let start =
        parse(&serde_json::json!({"index.routing.allocation.exclude._name": "n1"})).unwrap();
    let update = update(r#"{"index.routing.allocation.exclude._name": null}"#).unwrap();
    let mut settings = start;
    settings
        .update(
            &update,
            "logs",
            "uuid",
            &crate::mapping::Mappings::default(),
            false,
        )
        .unwrap();
    assert!(settings.routing_allocation.is_empty());
}

#[test]
fn append_only_indices_are_refused_as_not_supported() {
    let refused = parse(&serde_json::json!({"append_only": {"enabled": true}})).unwrap_err();
    assert_eq!(
        refused.kind,
        crate::error::ErrorKind::IllegalArgumentException
    );
    assert_eq!(
        refused.reason,
        "[index.append_only.enabled] is not supported by Edgewit"
    );
}

/// The catalog of an older release has no such settings, and an index without them is written as before.
#[test]
fn settings_without_effect_are_absent_from_the_stored_form_until_set() {
    let plain = serde_json::to_value(IndexSettings::default()).unwrap();
    assert_eq!(
        plain,
        serde_json::json!({"number_of_shards": 1, "number_of_replicas": 1})
    );
    let set = parse(&serde_json::json!({"codec": "zlib", "priority": 3})).unwrap();
    let stored = serde_json::to_value(&set).unwrap();
    assert_eq!(
        serde_json::from_value::<IndexSettings>(stored).unwrap(),
        set
    );
}

/// The mappings of an index take these from here, and only a closed index changes them.
#[rstest]
#[case("ignore_malformed", "true", |skips: Skips| skips.malformed)]
#[case("coerce", "false", |skips: Skips| skips.strict)]
fn settings_of_values_change_while_the_index_is_closed(
    #[case] name: &str,
    #[case] value: &str,
    #[case] is_set: fn(Skips) -> bool,
) {
    let change = |settings: &mut IndexSettings, value: &str, closed: bool| {
        let body = format!(r#"{{"index.mapping.{name}": {value}}}"#);
        let mappings = mappings(&serde_json::json!({}));
        settings.update(&update(&body)?, "logs", "uuid1", &mappings, closed)
    };
    let mut settings = IndexSettings::default();

    let open = change(&mut settings, value, false).unwrap_err();
    assert_eq!(
        open.reason,
        format!(
            "Can't update non dynamic settings [[index.mapping.{name}]] for open indices [[logs/uuid1]]"
        )
    );
    assert!(!is_set(settings.lenient.skips()));

    change(&mut settings, value, true).unwrap();
    assert!(is_set(settings.lenient.skips()));
    let mut shown = serde_json::json!({});
    settings.lenient.render(&mut shown);
    assert_eq!(shown["mapping"][name], value);

    change(&mut settings, "null", true).unwrap();
    assert!(!is_set(settings.lenient.skips()));

    change(&mut settings, value, true).unwrap();
    change(&mut settings, &(value != "true").to_string(), true).unwrap();
    assert!(!is_set(settings.lenient.skips()));
}
