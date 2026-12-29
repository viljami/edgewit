use rstest::rstest;
use serde_json::json;

use super::*;

/// The limits when the setting `name` is `value` and the others are what OpenSearch has.
fn with(name: &str, value: &str) -> Limits {
    Limits::of(|asked| {
        let default = match asked {
            MONITORS | PPL_SUBJECT => "1000",
            TRIGGERS | PPL_TRIGGERS => "10",
            THROTTLE => "24h",
            MESSAGES => "50",
            PATIENCE | PPL_PATIENCE => "30s",
            HISTORY => "true",
            ALERTS_KEPT | FINDINGS_KEPT | COMMENTS_KEPT => "60d",
            PPL_QUERY => "2000",
            PPL_ROWS => "10000",
            PPL_SHOWN | PPL_MESSAGE => "3000",
            _ => panic!("{asked} has no default"),
        };
        if asked == name { value } else { default }.to_owned()
    })
}

#[test]
fn the_defaults_are_those_of_opensearch() {
    assert_eq!(with("", ""), DEFAULT);
}

#[rstest]
#[case::monitors(MONITORS, "7", Limits { monitors: 7, ..DEFAULT })]
#[case::less_than_none(MONITORS, "-1", Limits { monitors: 0, ..DEFAULT })]
#[case::triggers(TRIGGERS, "0", Limits { triggers: 0, ..DEFAULT })]
#[case::throttle(THROTTLE, "90m", Limits { throttle: Duration::from_secs(5400), ..DEFAULT })]
#[case::messages(MESSAGES, "3", Limits { messages: 3, ..DEFAULT })]
#[case::any_number_of_messages(MESSAGES, "-1", Limits { messages: usize::MAX, ..DEFAULT })]
#[case::patience(PATIENCE, "5s", Limits { patience: Duration::from_secs(5), ..DEFAULT })]
#[case::no_history(HISTORY, "false", Limits { keeps_history: false, ..DEFAULT })]
#[case::alerts(ALERTS_KEPT, "1d", Limits { alerts_kept: DAY, ..DEFAULT })]
#[case::findings(FINDINGS_KEPT, "1d", Limits { findings_kept: DAY, ..DEFAULT })]
#[case::comments(COMMENTS_KEPT, "0s", Limits { comments_kept: Duration::ZERO, ..DEFAULT })]
#[case::ppl_triggers(PPL_TRIGGERS, "0", Limits { ppl_triggers: 0, ..DEFAULT })]
#[case::ppl_patience(PPL_PATIENCE, "5s", Limits { ppl_patience: Duration::from_secs(5), ..DEFAULT })]
#[case::ppl_query(PPL_QUERY, "7", Limits { ppl_query: 7, ..DEFAULT })]
#[case::ppl_rows(PPL_ROWS, "7", Limits { ppl_rows: 7, ..DEFAULT })]
#[case::ppl_shown(PPL_SHOWN, "7", Limits { ppl_shown: 7, ..DEFAULT })]
#[case::ppl_subject(PPL_SUBJECT, "100", Limits { ppl_subject: 100, ..DEFAULT })]
#[case::ppl_message(PPL_MESSAGE, "1000", Limits { ppl_message: 1000, ..DEFAULT })]
fn a_setting_changes_its_limit(#[case] name: &str, #[case] value: &str, #[case] expected: Limits) {
    assert_eq!(with(name, value), expected);
}

/// As many triggers as `throttles`, each with an action whose messages wait for so many minutes.
fn triggers(throttles: &[u32]) -> Vec<Trigger> {
    let trigger = |minutes: &u32| {
        let action = json!({
            "name": "tell", "destination_id": "c", "message_template": {"source": "m"},
            "throttle": {"value": minutes, "unit": "MINUTES"},
        });
        let trigger = json!({"query_level_trigger": {
            "name": "t", "severity": "1", "actions": [action],
            "condition": {"script": {"source": "return true", "lang": "painless"}},
        }});
        Trigger::parse(&trigger, &mut || "id".to_owned()).expect("a trigger")
    };
    throttles.iter().map(trigger).collect()
}

#[rstest]
#[case::as_many(2, None)]
#[case::one_more(
    1,
    Some("The current cluster settings only allow up to 1 triggers per monitor.")
)]
fn triggers_are_counted(#[case] triggers_allowed: usize, #[case] expected: Option<&str>) {
    let limits = Limits {
        triggers: triggers_allowed,
        ..DEFAULT
    };
    let checked = limits.check_count(&triggers(&[1, 1]));
    assert_eq!(checked.err(), expected.map(Refusal::bad));
}

#[rstest]
#[case::as_long(90, None)]
#[case::longer(89, Some("Can only set throttle period less than or equal to 1.4h"))]
fn a_throttle_is_at_most_as_long(#[case] minutes: u64, #[case] expected: Option<&str>) {
    let limits = Limits {
        throttle: Duration::from_secs(minutes * 60),
        ..DEFAULT
    };
    let checked = limits.check_throttles(&triggers(&[1, 90]));
    assert_eq!(checked.err(), expected.map(Refusal::bad));
}
