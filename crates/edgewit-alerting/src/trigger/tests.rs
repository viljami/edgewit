use rstest::rstest;

use super::*;

fn over_results() -> Value {
    json!({
        "id": "t1",
        "name": "many",
        "severity": "2",
        "condition": {"script": {"source": "ctx.results[0].hits.total.value > 1", "lang": "painless"}},
        "actions": [{
            "id": "a1",
            "name": "tell",
            "destination_id": "c1",
            "message_template": {"source": "m", "lang": "mustache"},
            "throttle_enabled": false,
        }],
    })
}

fn over_buckets() -> Value {
    json!({
        "id": "t1",
        "name": "many",
        "severity": "2",
        "condition": {
            "buckets_path": {"c": "_count"},
            "parent_bucket_path": "hosts",
            "script": {"source": "params.c > 1", "lang": "painless"},
            "gap_policy": "skip",
        },
        "actions": [],
    })
}

fn parse(value: &Value) -> Result<Trigger, Refusal> {
    let mut made = 0;
    Trigger::parse(value, &mut || {
        made += 1;
        format!("made{made}")
    })
}

#[rstest]
#[case::over_results(json!({"query_level_trigger": over_results()}))]
#[case::over_buckets(json!({"bucket_level_trigger": over_buckets()}))]
fn a_trigger_is_shown_as_it_was_given(#[case] value: Value) {
    assert_eq!(parse(&value).unwrap().render(), value);
}

#[rstest]
#[case::params(json!({"source": "ctx.results.size() > params.most", "lang": "painless", "params": {"most": 1.5}}))]
#[case::beyond_reading(json!({"source": "foo bar(", "lang": "painless"}))]
#[case::object(
    json!({"source": {"a": 1}, "lang": "painless", "options": {"content_type": "application/json; charset=UTF-8"}})
)]
fn the_script_of_a_condition_is_kept_as_it_is(#[case] script: Value) {
    let mut value = over_results();
    value["condition"]["script"] = script;
    let value = json!({"query_level_trigger": value});
    assert_eq!(parse(&value).unwrap().render(), value);
}

#[test]
fn a_trigger_without_its_kind_looks_at_results() {
    let expected = json!({"query_level_trigger": over_results()});
    assert_eq!(parse(&over_results()).unwrap().render(), expected);
}

#[test]
fn a_trigger_gets_the_ids_and_severity_it_does_not_have() {
    let mut value = over_results();
    value["id"] = json!("");
    value["severity"] = json!(null);
    value["actions"][0]["id"] = json!(null);
    let trigger = parse(&value).unwrap();
    assert_ne!(trigger.id, trigger.actions[0].id);
    assert!(trigger.id.starts_with("made") && trigger.actions[0].id.starts_with("made"));
    assert_eq!(trigger.severity, "1");
}

#[rstest]
#[case::kind(json!({"remote_monitor_trigger": {}}),
    "[remote_monitor_trigger] is not supported by Edgewit: use query_level_trigger, bucket_level_trigger, \
     document_level_trigger or ppl_trigger")]
#[case::documents(json!({"document_level_trigger": {"name": "x", "condition": {"script": {"source": "true"}}}}),
    "The condition [true] of the trigger [x] is not supported by Edgewit: it may ask for query[id=…], query[name=…] \
     and query[tag=…], with && || ! and parentheses, or be [return true]")]
#[case::name(json!({"query_level_trigger": {}}), "[name] is missing")]
#[case::condition(json!({"name": "x"}), "[condition] is missing")]
#[case::script(json!({"name": "x", "condition": {}}), "[script] is missing")]
#[case::language(
    json!({"name": "x", "condition": {"script": {"source": "1", "lang": "mustache"}}}),
    "Invalid script language. Allowed languages are [painless]"
)]
#[case::stored(
    json!({"name": "x", "condition": {"script": {"id": "many"}}}),
    "Invalid script language. Allowed languages are [painless]"
)]
#[case::text(json!({"name": "x", "condition": {"script": "true"}}), "[script] must be an object")]
#[case::field(
    json!({"name": "x", "condition": {"script": {"source": "true", "zz": 1}}}),
    "[1:18] [script] unknown field [zz]"
)]
#[case::options(
    json!({"name": "x", "condition": {"script": {"source": "true", "options": {"a": "b"}}}}),
    "illegal compiler options [{a=b}] specified"
)]
fn a_trigger_that_cannot_be_used_is_refused(#[case] value: Value, #[case] reason: &str) {
    assert_eq!(parse(&value), Err(Refusal::bad(reason)));
}

#[test]
fn messages_see_the_trigger_without_its_messages() {
    let model = parse(&over_results()).unwrap().model();
    assert_eq!(model["name"], "many");
    assert_eq!(
        model["actions"],
        json!([{"id": "a1", "name": "tell", "destination_id": "c1", "throttle_enabled": false}])
    );
}
