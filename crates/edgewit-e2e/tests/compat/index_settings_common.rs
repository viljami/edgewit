//! The index settings that clients, log shippers and their default templates send, as OpenSearch 3.10.1 takes them:
//! Logstash's and Data Prepper's templates send `translog.durability`, `translog.sync_interval` and
//! `append_only.enabled`; the others are common in templates written by hand.
//! <https://docs.opensearch.org/3.10/install-and-configure/configuring-opensearch/index-settings/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, get_index, put_index, unique_name},
};

const FIXED: &[&str] = &[
    "index.codec",
    "index.number_of_routing_shards",
    "index.append_only.enabled",
];

/// The body of a 400 whose root cause is the error itself.
fn refusal(kind: &str, reason: &str, caused_by: Option<Value>) -> Value {
    let mut error = json!({
        "root_cause": [{"type": kind, "reason": reason}],
        "type": kind,
        "reason": reason,
    });
    if let Some(caused_by) = caused_by {
        error["caused_by"] = caused_by;
    }
    json!({"error": error, "status": 400})
}

fn illegal(reason: &str) -> Value {
    refusal("illegal_argument_exception", reason, None)
}

fn not_a_number(value: &str, setting: &str) -> Value {
    refusal(
        "illegal_argument_exception",
        &format!("Failed to parse value [{value}] for setting [{setting}]"),
        Some(json!({
            "type": "number_format_exception",
            "reason": format!("For input string: \"{value}\""),
        })),
    )
}

/// `settings.index` of `name` at `setting`, a dotted `index.` key.
async fn stored(name: &str, setting: &str) -> Value {
    let pointer = format!("/settings/{}", setting.replace('.', "/"));
    get_index(name)
        .await
        .pointer(&pointer)
        .cloned()
        .unwrap_or(Value::Null)
}

#[rstest]
#[case::codec_default("index.codec", json!("default"), "default")]
#[case::codec_lz4("index.codec", json!("lz4"), "lz4")]
#[case::codec_best_compression("index.codec", json!("best_compression"), "best_compression")]
#[case::codec_zlib("index.codec", json!("zlib"), "zlib")]
#[case::durability_async("index.translog.durability", json!("async"), "async")]
#[case::durability_upper_case("index.translog.durability", json!("REQUEST"), "REQUEST")]
#[case::sync_interval("index.translog.sync_interval", json!("1s"), "1s")]
#[case::routing_shards("index.number_of_routing_shards", json!(30), "30")]
#[case::priority("index.priority", json!(100), "100")]
#[case::append_only_off("index.append_only.enabled", json!(false), "false")]
#[tokio::test]
async fn a_common_setting_is_stored_and_shown(
    #[case] setting: &str,
    #[case] value: Value,
    #[case] shown: &str,
) {
    let name = unique_name("common-settings");
    let body = json!({"settings": {setting: value}});

    let created = put_index(&name, Some(&body)).await.status();
    let kept = stored(&name, setting).await;
    let change = json!({setting: value}).to_string();
    let (changed, answer) = call("PUT", &format!("/{name}/_settings"), Some(&change)).await;
    let index = get_index(&name).await;
    delete_index_quietly(&name).await;

    assert_eq!(created, StatusCode::OK);
    assert_eq!(kept, shown);
    if FIXED.contains(&setting) {
        let uuid = index["settings"]["index"]["uuid"].as_str().unwrap();
        assert_eq!(changed, StatusCode::BAD_REQUEST);
        assert_eq!(
            answer,
            illegal(&format!(
                "Can't update non dynamic settings [[{setting}]] for open indices [[{name}/{uuid}]]"
            ))
        );
    } else {
        assert_eq!(answer, json!({"acknowledged": true}));
    }
}

#[tokio::test]
async fn a_dynamic_common_setting_changes_and_resets() {
    let name = unique_name("common-settings");
    let settings = json!({"settings": {"priority": 5, "translog": {"durability": "async"}}});
    assert_eq!(put_index(&name, Some(&settings)).await.status(), 200);
    let path = format!("/{name}/_settings");

    ok("PUT", &path, Some(r#"{"index.priority": 7}"#)).await;
    let changed = stored(&name, "index.priority").await;
    let reset = r#"{"index": {"priority": null, "translog.durability": null}}"#;
    ok("PUT", &path, Some(reset)).await;
    let priority = stored(&name, "index.priority").await;
    let translog = stored(&name, "index.translog").await;
    delete_index_quietly(&name).await;

    assert_eq!(changed, "7");
    assert_eq!((priority, translog), (Value::Null, Value::Null));
}

#[rstest]
#[case::codec(
    json!({"codec": "bogus"}),
    illegal("unknown value for [index.codec] must be one of [default, lz4, best_compression, zlib] but was: bogus")
)]
#[case::codec_upper_case(
    json!({"codec": "ZLIB"}),
    illegal("unknown value for [index.codec] must be one of [default, lz4, best_compression, zlib] but was: ZLIB")
)]
#[case::durability(
    json!({"translog.durability": "bogus"}),
    illegal("No enum constant org.opensearch.index.translog.Translog.Durability.BOGUS")
)]
#[case::sync_interval_too_short(
    json!({"translog.sync_interval": "50ms"}),
    illegal("failed to parse value [50ms] for setting [index.translog.sync_interval], must be >= [100ms]")
)]
#[case::sync_interval_minus_one(
    json!({"translog.sync_interval": "-1"}),
    illegal("failed to parse value [-1] for setting [index.translog.sync_interval], must be >= [100ms]")
)]
#[case::sync_interval_without_unit(
    json!({"translog.sync_interval": "5"}),
    illegal(
        "failed to parse setting [index.translog.sync_interval] with value [5] as a time value: unit is missing or \
         unrecognized"
    )
)]
#[case::routing_shards_zero(
    json!({"number_of_routing_shards": 0}),
    illegal("Failed to parse value [0] for setting [index.number_of_routing_shards] must be >= 1")
)]
#[case::routing_shards_word(
    json!({"number_of_routing_shards": "a"}),
    not_a_number("a", "index.number_of_routing_shards")
)]
#[case::routing_shards_below_shards(
    json!({"number_of_shards": 3, "number_of_routing_shards": 1}),
    illegal("index.number_of_routing_shards [1] must be >= index.number_of_shards [3]")
)]
#[case::routing_shards_no_multiple(
    json!({"number_of_shards": 2, "number_of_routing_shards": 3}),
    illegal("the number of source shards [2] must be a factor of [3]")
)]
#[case::priority_negative(
    json!({"priority": -1}),
    illegal("Failed to parse value [-1] for setting [index.priority] must be >= 0")
)]
#[case::priority_too_large(json!({"priority": 3_000_000_000_i64}), not_a_number("3000000000", "index.priority"))]
#[case::append_only(
    json!({"append_only.enabled": "x"}),
    illegal("Failed to parse value [x] as only [true] or [false] are allowed.")
)]
#[case::unknown(
    json!({"nosuch": 1}),
    refusal(
        "settings_exception",
        "unknown setting [index.nosuch] please check that any required plugins are installed, or check the breaking \
         changes documentation for removed settings",
        None
    )
)]
#[tokio::test]
async fn a_bad_value_is_refused(#[case] settings: Value, #[case] expected: Value) {
    let name = unique_name("common-settings");

    let body = json!({"settings": settings}).to_string();
    let (status, answer) = call("PUT", &format!("/{name}"), Some(&body)).await;
    delete_index_quietly(&name).await;

    assert_eq!(status, StatusCode::BAD_REQUEST, "{answer}");
    assert_eq!(answer, expected);
}

/// The settings of Data Prepper's time series template and of its span template (`append_only`).
#[tokio::test]
async fn a_log_shippers_template_applies_to_its_index() {
    let name = unique_name("shipper");
    let template = json!({
        "index_patterns": [format!("{name}*")],
        "priority": 900,
        "template": {"settings": {
            "number_of_shards": 1,
            "index.refresh_interval": "1s",
            "index.translog.durability": "async",
            "index.translog.sync_interval": "1s",
            "index.append_only.enabled": false,
        }},
    })
    .to_string();
    let path = format!("/_index_template/{name}");

    ok("PUT", &path, Some(&template)).await;
    let created = put_index(&name, None).await.status();
    let mut index = get_index(&name).await["settings"]["index"].clone();
    delete_index_quietly(&name).await;
    ok("DELETE", &path, None).await;

    assert_eq!(created, StatusCode::OK);
    for key in ["creation_date", "uuid", "provided_name", "version"] {
        index.as_object_mut().unwrap().remove(key);
    }
    assert_eq!(
        index,
        json!({
            "number_of_replicas": "1", "number_of_shards": "1", "refresh_interval": "1s",
            "replication": {"type": "DOCUMENT"},
            "translog": {"durability": "async", "sync_interval": "1s"},
            "append_only": {"enabled": "false"},
        })
    );
}
