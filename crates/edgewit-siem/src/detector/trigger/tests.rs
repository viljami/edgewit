use rstest::rstest;

use super::*;

fn parsed(value: &Value) -> Result<Trigger, Refusal> {
    Trigger::parse(value, &mut || "new".to_owned())
}

#[rstest]
#[case::anything(json!({}), "return true")]
#[case::levels(json!({"sev_levels": ["high", "low"]}), "(query[tag=high] || query[tag=low])")]
#[case::all(
    json!({"types": ["linux"], "ids": ["r"], "sev_levels": ["high"], "tags": ["t"]}),
    "(query[tag=linux]) && (query[id=r]) && (query[tag=high]) && (query[tag=t])"
)]
fn a_trigger_is_a_condition(#[case] mut value: Value, #[case] condition: &str) {
    value["name"] = json!("bad");
    value["severity"] = json!("1");
    let trigger = parsed(&value).unwrap();
    let monitored = trigger.monitored();
    let monitored = &monitored["document_level_trigger"];
    assert_eq!(monitored["condition"]["script"]["source"], condition);
    assert_eq!(
        (&monitored["id"], &monitored["name"]),
        (&json!("new"), &json!("bad"))
    );
    assert_eq!(parsed(&trigger.render()).unwrap(), trigger);
}

#[test]
fn a_trigger_keeps_its_id_and_its_messages() {
    let action = json!({
        "id": "a",
        "name": "tell",
        "destination_id": "hook",
        "message_template": {"source": "found"},
    });
    let value = json!({"id": "t", "name": "bad", "severity": "1", "actions": [action]});
    let trigger = parsed(&value).unwrap();
    for shown in [
        trigger.render(),
        trigger.monitored()["document_level_trigger"].clone(),
    ] {
        assert_eq!(shown["id"], "t");
        assert_eq!(shown["actions"][0]["destination_id"], "hook");
    }
}

#[rstest]
#[case::no_name(json!({"severity": "1"}))]
#[case::no_severity(json!({"name": "bad"}))]
#[case::threats(json!({"name": "bad", "severity": "1", "detection_types": ["rules", "threat_intel"]}))]
#[case::a_number(json!({"name": "bad", "severity": "1", "tags": [1]}))]
fn a_trigger_is_refused(#[case] value: Value) {
    assert_eq!(parsed(&value).unwrap_err().status, 400);
}
