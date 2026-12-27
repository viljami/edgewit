use edgewit_alerting::monitor::Input;
use rstest::rstest;

use super::*;

const NOW: i64 = 1_798_396_171_856;

fn body() -> Value {
    json!({
        "name": "sign-ins",
        "detector_type": "Linux",
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"detector_input": {
            "description": "sshd",
            "indices": ["logins"],
            "custom_rules": [{"id": "r1"}, {"id": "r2"}, {"id": "r1"}],
            "pre_packaged_rules": [],
        }}],
        "triggers": [{"name": "bad", "severity": "1", "sev_levels": ["high"]}],
    })
}

fn parsed(body: &Value, now: i64) -> Result<Detector, Refusal> {
    Detector::parse(body, now, &mut || "new".to_owned())
}

#[test]
fn a_detector_is_read_as_it_was_kept() {
    let detector = parsed(&body(), NOW).unwrap();
    assert_eq!(detector.log_type, "linux");
    assert_eq!(detector.rules, ["r1", "r2"]);
    assert_eq!(detector.enabled, Some(NOW));
    let source = detector.source();
    assert_eq!(source["last_update_time"], NOW);
    assert_eq!(source["triggers"][0]["id"], "new");
    assert_eq!(Detector::read(&source).unwrap(), detector);
    let shown = shown(&source);
    assert_eq!(shown.get("type"), None);
    assert_eq!(shown["enabled_time"], "2026-12-27T18:29:31.856Z");
    assert_eq!(shown["last_update_time"], shown["enabled_time"]);
}

#[rstest]
#[case::stays_on(true, true, Some(1))]
#[case::is_turned_on(false, true, Some(2))]
#[case::is_turned_off(true, false, None)]
fn the_time_it_was_turned_on(#[case] before: bool, #[case] after: bool, #[case] at: Option<i64>) {
    let detector = |enabled: bool, now| {
        let mut body = body();
        body["enabled"] = json!(enabled);
        parsed(&body, now).unwrap()
    };
    let replaced = detector(after, 2).replacing(&detector(before, 1));
    assert_eq!(replaced.enabled, at);
    assert_eq!(Detector::read(&replaced.source()).unwrap().enabled, at);
}

#[rstest]
#[case::name("/name", json!(null), "Detector name is null")]
#[case::log_type("/detector_type", json!(null), "Detector type is null")]
#[case::schedule("/schedule", json!(null), "Detector schedule is null")]
#[case::inputs("/inputs", json!([]), "A detector needs one [detector_input]")]
#[case::indices("/inputs/0/detector_input/indices", json!([]), "[indices] of a detector is missing")]
#[case::rules("/inputs/0/detector_input/custom_rules", json!([{}]), "A rule in [custom_rules] has no [id]")]
#[case::triggers("/triggers", json!(vec![json!({"name": "a", "severity": "1"}); 11]), "A detector has at most 10 triggers")]
fn a_detector_is_refused(#[case] field: &str, #[case] value: Value, #[case] reason: &str) {
    let mut body = body();
    *body.pointer_mut(field).unwrap() = value;
    assert_eq!(parsed(&body, NOW), Err(Refusal::bad(reason)));
}

#[rstest]
#[case::threats("threat_intel_enabled", json!(true), "[threat_intel_enabled] is not supported")]
#[case::ready_rules("inputs", json!([{"detector_input": {"indices": ["x"], "pre_packaged_rules": [{"id": "x"}]}}]), "[pre_packaged_rules] is not supported")]
fn what_edgewit_does_not_have_is_refused(
    #[case] field: &str,
    #[case] value: Value,
    #[case] reason: &str,
) {
    let mut body = body();
    body[field] = value;
    let refused = parsed(&body, NOW).unwrap_err();
    assert!(refused.reason.starts_with(reason), "{}", refused.reason);
}

#[test]
fn ten_triggers_are_enough() {
    let mut body = body();
    body["triggers"] = json!(vec![json!({"name": "a", "severity": "1"}); 10]);
    body["threat_intel_enabled"] = json!(false);
    assert_eq!(parsed(&body, NOW).unwrap().triggers.len(), 10);
}

fn rule(title: &str, level: &str) -> Rule {
    let text = format!(
        "{{title: {title}, id: 25b9c01c-350d-4b95-bed1-836d04a4f324, description: d, status: test, author: a, \
         date: 2026/01/02, tags: [attack.t1078], logsource: {{product: linux}}, level: {level}, \
         detection: {{one: {{event: x}}, two: {{user: ann}}, condition: [one, two]}}}}"
    );
    Rule::parse(&text, log_type::fields("linux").unwrap()).unwrap()
}

#[test]
fn a_detector_is_a_monitor() {
    let mut body = body();
    body["enabled"] = json!(false);
    let detector = parsed(&body, NOW).unwrap();
    let (first, second) = (rule("One", "high"), rule("Two", "low"));
    let monitor = detector
        .monitor(&[("r1", &first), ("r2", &second)])
        .unwrap();
    assert_eq!((monitor.name.as_str(), monitor.enabled), ("sign-ins", None));
    assert_eq!(monitor.triggers.len(), 1);
    let Some(Input::Documents(input)) = &monitor.input else {
        panic!("{monitor:?}");
    };
    assert_eq!(input.indices, ["logins"]);
    let rendered = monitor.render();
    let queries = &rendered["inputs"][0]["doc_level_input"]["queries"];
    let first = json!({
        "id": "r1",
        "name": "One",
        "fields": [],
        "query": "event: \"x\" OR user: \"ann\"",
        "tags": ["high", "linux", "attack.t1078"],
        "query_field_names": ["event", "user"],
    });
    assert_eq!(queries[0], first);
    assert_eq!(queries[1]["id"], "r2");
}
