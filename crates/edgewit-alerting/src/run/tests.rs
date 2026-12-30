mod clusters;

use rstest::rstest;

use super::*;
use crate::alert::Told;

const NOW: i64 = 1_798_048_667_000;

fn monitor(kind: &str, trigger: &Value) -> Monitor {
    let monitor = json!({
        "name": "errors",
        "monitor_type": kind,
        "schedule": {"period": {"interval": 1, "unit": "MINUTES"}},
        "inputs": [{"search": {"indices": ["logs"], "query": {}}}],
        "triggers": [trigger],
    });
    Monitor::parse(&monitor, NOW, &mut String::new).unwrap()
}

fn action(message: &str, more: &Value) -> Value {
    let mut action = json!({
        "id": "a1",
        "name": "tell",
        "destination_id": "c1",
        "message_template": {"source": message},
    });
    for (name, value) in more.as_object().unwrap() {
        action[name] = value.clone();
    }
    action
}

fn over_results(condition: &str, action: &Value) -> Monitor {
    let trigger = json!({"id": "t1", "name": "many", "severity": "3",
        "condition": {"script": {"source": condition}}, "actions": [action]});
    monitor(
        "query_level_monitor",
        &json!({"query_level_trigger": trigger}),
    )
}

fn over_buckets(condition: &str, action: &Value) -> Monitor {
    let trigger = json!({"id": "t1", "name": "many", "severity": "3",
        "condition": {"buckets_path": {"c": "_count"}, "parent_bucket_path": "hosts",
            "script": {"source": condition}},
        "actions": [action]});
    monitor(
        "bucket_level_monitor",
        &json!({"bucket_level_trigger": trigger}),
    )
}

fn found(monitor: &Monitor, result: Result<Value, String>) -> Found<'_> {
    Found {
        scripts: Scripts::default(),
        monitor,
        id: "m1",
        version: 4,
        execution: "m1_x",
        start: NOW - 60_000,
        end: NOW,
        result,
        ppl: Answers::default(),
        cluster: None,
        now: NOW,
    }
}

/// What the only trigger says, with names for new alerts that count up.
fn judge(found: &Found<'_>, open: &[Alert]) -> Outcome {
    let mut made = 0;
    let mut outcomes = found.judge(open, &mut || {
        made += 1;
        format!("new{made}")
    });
    assert_eq!(outcomes.len(), 1);
    outcomes.remove(0)
}

fn open(state: State, bucket: Option<&str>) -> Alert {
    let origin = Origin {
        monitor_id: "m1",
        monitor_version: 3,
        monitor_name: "errors",
        execution_id: "m1_before",
        trigger_id: "t1",
        trigger_name: "many",
        severity: "3",
    };
    let id = bucket.map_or("old".to_owned(), |key| format!("old-{key}"));
    let mut alert = Alert::new(id, origin, 5);
    alert.state = state;
    alert.agg_alert_content =
        bucket.map(|key| json!({"parent_bucket_path": "hosts", "bucket_keys": [key]}));
    alert
}

fn hits(total: u64) -> Value {
    json!({"hits": {"total": {"value": total}}})
}

fn hosts(counts: &[(&str, u64)]) -> Value {
    let buckets = counts
        .iter()
        .map(|(key, count)| json!({"key": key, "doc_count": count}));
    json!({"aggregations": {"hosts": {"buckets": buckets.collect::<Vec<_>>()}}})
}

const MANY: &str = "ctx.results[0].hits.total.value > 1";

#[rstest]
#[case::first(2, None, Some(("new1", State::Active)), 1)]
#[case::again(2, Some(State::Active), Some(("old", State::Active)), 1)]
#[case::after_an_error(2, Some(State::Error), Some(("old", State::Active)), 1)]
#[case::while_somebody_works_on_it(2, Some(State::Acknowledged), Some(("old", State::Acknowledged)), 0)]
#[case::no_more(1, Some(State::Active), Some(("old", State::Completed)), 0)]
#[case::fixed(1, Some(State::Acknowledged), Some(("old", State::Completed)), 0)]
#[case::nothing(1, None, None, 0)]
fn an_alert_lives_as_long_as_its_condition_holds(
    #[case] total: u64,
    #[case] before: Option<State>,
    #[case] after: Option<(&str, State)>,
    #[case] messages: usize,
) {
    let monitor = over_results(MANY, &action("m", &json!({})));
    let before: Vec<Alert> = before.into_iter().map(|state| open(state, None)).collect();
    let outcome = judge(&found(&monitor, Ok(hits(total))), &before);
    let alerts: Vec<_> = outcome
        .alerts
        .iter()
        .map(|alert| (alert.id.as_str(), alert.state))
        .collect();
    assert_eq!(alerts, after.into_iter().collect::<Vec<_>>());
    assert_eq!(
        (outcome.fired, outcome.messages.len()),
        (total > 1, messages)
    );
}

#[rstest]
#[case::nobody(State::Active, false)]
#[case::somebody(State::Acknowledged, true)]
fn a_condition_knows_whether_somebody_works_on_the_alert(
    #[case] state: State,
    #[case] known: bool,
) {
    let monitor = over_results("ctx.alert.alert.acknowledged", &action("", &json!({})));
    let outcome = judge(&found(&monitor, Ok(hits(1))), &[open(state, None)]);
    assert_eq!((outcome.fired, outcome.error), (known, None));
}

#[test]
fn alerts_of_other_triggers_and_those_that_are_over_stay_out() {
    let monitor = over_results(MANY, &action("m", &json!({})));
    let mut other = open(State::Active, None);
    other.trigger_id = "t2".to_owned();
    let outcome = judge(
        &found(&monitor, Ok(hits(2))),
        &[other, open(State::Completed, None)],
    );
    assert_eq!(outcome.alerts[0].id, "new1");
}

#[test]
fn a_message_tells_about_the_run() {
    let text = "{{ctx.monitor.name}} {{ctx.monitor._id}} v{{ctx.monitor._version}} {{ctx.trigger.name}} \
                {{ctx.trigger.severity}} {{ctx.periodStart}} {{ctx.periodEnd}} n={{ctx.results.0.hits.total.value}} \
                {{ctx.error}}{{ctx.alert.id}}";
    let subject = json!({"subject_template": {"source": "S {{ctx.monitor.name}}"}});
    let monitor = over_results(MANY, &action(text, &subject));
    let outcome = judge(&found(&monitor, Ok(hits(2))), &[open(State::Active, None)]);
    let message = &outcome.messages[0];
    assert_eq!(
        message.text,
        "errors m1 v4 many 3 2026-12-23T17:56:47.000Z 2026-12-23T17:57:47.000Z n=2 old"
    );
    assert_eq!(
        (message.title(), message.channel.as_str()),
        ("S errors", "c1")
    );
}

#[rstest]
#[case::none(json!({}))]
#[case::empty(json!({"subject_template": {"source": "{{ctx.zz}}"}}))]
fn a_message_without_a_subject_has_the_title_of_opensearch(#[case] more: Value) {
    let monitor = over_results(MANY, &action("m", &more));
    let outcome = judge(&found(&monitor, Ok(hits(2))), &[]);
    assert_eq!(outcome.messages[0].title(), "Alerting-Notification Action");
}

#[rstest]
#[case::no_results(
    MANY,
    Err("all shards failed".to_owned()),
    "Failed fetching inputs:\nall shards failed",
    1
)]
#[case::condition_that_cannot_tell(
    "ctx.results[0].zz > 1",
    Ok(hits(2)),
    "Failed evaluating trigger:\nruntime error",
    1
)]
#[case::no_results_and_nothing_fires(
    "ctx.results.size() > 0",
    Err("gone".to_owned()),
    "Failed fetching inputs:\ngone",
    0
)]
fn a_run_that_cannot_tell_makes_an_alert_that_says_why(
    #[case] condition: &str,
    #[case] result: Result<Value, String>,
    #[case] error: &str,
    #[case] messages: usize,
) {
    let monitor = over_results(condition, &action("m", &json!({})));
    let outcome = judge(&found(&monitor, result), &[open(State::Acknowledged, None)]);
    let alert = &outcome.alerts[0];
    assert_eq!(
        (alert.state, alert.error_message.as_deref()),
        (State::Error, Some(error))
    );
    assert_eq!(outcome.messages.len(), messages);
}

#[test]
fn a_message_waits_while_the_last_is_recent() {
    let throttle = json!({"throttle_enabled": true, "throttle": {"value": 10, "unit": "MINUTES"}});
    let monitor = over_results(MANY, &action("m", &throttle));
    let mut before = open(State::Active, None);
    before.tell("a1", Some(NOW - 60_000));
    let found = found(&monitor, Ok(hits(2)));
    let mut outcome = judge(&found, &[before]);
    assert_eq!(outcome.messages[0].fate, Fate::Waits);
    outcome.settle();
    let expected = [Told {
        action_id: "a1".to_owned(),
        last_execution_time: Some(NOW - 60_000),
        throttled_count: 1,
    }];
    assert_eq!(outcome.alerts[0].action_execution_results, expected);
    assert_eq!(
        found.answer(&[outcome])["trigger_results"]["t1"]["action_results"]["a1"],
        json!({"id": "a1", "name": "tell", "output": {}, "throttled": true, "executionTime": null, "error": null})
    );
}

#[rstest]
#[case::sent(
    Fate::Sent(NOW + 9, Some("ok".to_owned())),
    json!({"subject": "", "message": "m", "messageId": "ok"}),
    json!(null)
)]
#[case::tried(Fate::Sent(NOW + 9, None), json!({"subject": "", "message": "m"}), json!(null))]
#[case::failed(Fate::Failed(NOW + 9, "no".to_owned()), json!({}), json!("no"))]
fn the_answer_and_the_alert_say_what_became_of_a_message(
    #[case] fate: Fate,
    #[case] output: Value,
    #[case] error: Value,
) {
    let monitor = over_results(MANY, &action("m", &json!({})));
    let found = found(&monitor, Ok(hits(2)));
    let mut outcome = judge(&found, &[]);
    outcome.messages[0].fate = fate;
    outcome.settle();
    assert_eq!(outcome.alerts[0].told("a1"), Some(NOW + 9));
    assert_eq!(outcome.alerts[0].last_notification_time, Some(NOW + 9));
    let expected = json!({
        "monitor_name": "errors",
        "period_start": NOW - 60_000,
        "period_end": NOW,
        "error": null,
        "input_results": {"results": [{"hits": {"total": {"value": 2}}}], "ppl_query_results": [],
            "ppl_num_results": null, "error": null},
        "trigger_results": {"t1": {"name": "many", "triggered": true, "ppl_query_results": [], "error": null,
            "action_results": {"a1": {"id": "a1", "name": "tell", "output": output, "throttled": false,
                "executionTime": NOW + 9, "error": error}}}},
    });
    assert_eq!(found.answer(&[outcome]), expected);
}

const ABOUT: &str = "new={{#ctx.newAlerts}}[{{bucket_keys}}|{{parent_bucket_path}}|{{state}}]{{/ctx.newAlerts}} \
                     again={{#ctx.dedupedAlerts}}[{{bucket_keys}}]{{/ctx.dedupedAlerts}} \
                     done={{#ctx.completedAlerts}}[{{bucket_keys}}]{{/ctx.completedAlerts}}";

fn scope(scope: &Value) -> Value {
    json!({"action_execution_policy": {"action_execution_scope": scope}})
}

#[rstest]
#[case::for_new_and_known_ones_by_default(
    json!({}),
    &["new= again=[a] done=", "new=[b|hosts|ACTIVE] again= done="]
)]
#[case::for_those_that_are_wanted(
    scope(&json!({"per_alert": {"actionable_alerts": ["COMPLETED"]}})),
    &["new= again= done=[c]"]
)]
#[case::for_all(scope(&json!({"per_execution": {}})), &["new=[b|hosts|ACTIVE] again=[a] done=[c]"])]
fn a_trigger_over_buckets_has_messages(#[case] more: Value, #[case] expected: &[&str]) {
    let monitor = over_buckets("params.c > 1", &action(ABOUT, &more));
    let before = [
        open(State::Active, Some("a")),
        open(State::Active, Some("c")),
        open(State::Acknowledged, Some("d")),
    ];
    let result = Ok(hosts(&[("a", 2), ("b", 3), ("c", 1), ("d", 9)]));
    let outcome = judge(&found(&monitor, result), &before);
    let texts: Vec<&str> = outcome
        .messages
        .iter()
        .map(|message| message.text.as_str())
        .collect();
    assert_eq!(texts, expected);
    let alerts: Vec<_> = outcome
        .alerts
        .iter()
        .map(|alert| (alert.id.as_str(), alert.state))
        .collect();
    assert_eq!(
        alerts,
        [
            ("old-a", State::Active),
            ("new1", State::Active),
            ("old-d", State::Acknowledged),
            ("old-c", State::Completed)
        ]
    );
}

#[test]
fn nothing_is_sent_for_all_buckets_when_there_are_none() {
    let monitor = over_buckets(
        "params.c > 1",
        &action("m", &scope(&json!({"per_execution": {}}))),
    );
    let outcome = judge(&found(&monitor, Ok(hosts(&[("a", 1)]))), &[]);
    assert_eq!(
        (outcome.fired, outcome.messages.len(), outcome.alerts.len()),
        (false, 0, 0)
    );
}

#[rstest]
#[case::one_waits(json!({}), &[Fate::Waits, Fate::Ready])]
#[case::all_together_do_not(json!({"per_execution": {}}), &[Fate::Ready])]
fn a_message_about_buckets_waits_for_each(#[case] of: Value, #[case] fates: &[Fate]) {
    let mut more = json!({"throttle_enabled": true, "throttle": {"value": 10, "unit": "MINUTES"}});
    if of != json!({}) {
        more["action_execution_policy"] = scope(&of)["action_execution_policy"].clone();
    }
    let monitor = over_buckets("params.c > 1", &action("m", &more));
    let mut before = open(State::Active, Some("a"));
    before.tell("a1", Some(NOW));
    let outcome = judge(
        &found(&monitor, Ok(hosts(&[("a", 2), ("b", 2)]))),
        &[before],
    );
    let found: Vec<Fate> = outcome
        .messages
        .into_iter()
        .map(|message| message.fate)
        .collect();
    assert_eq!(found, fates);
}

#[test]
fn a_trigger_over_buckets_that_cannot_tell_says_so_and_ends_no_alert() {
    let monitor = over_buckets("params.c > 1", &action("{{ctx.error}}", &json!({})));
    let found = found(&monitor, Ok(hits(1)));
    let outcome = judge(&found, &[open(State::Active, Some("a"))]);
    assert_eq!(outcome.alerts, []);
    assert_eq!(outcome.messages[0].text, "[hosts] has no buckets");
    let answer = found.answer(&[outcome]);
    assert_eq!(
        answer["trigger_results"]["t1"],
        json!({"name": "many", "agg_result_buckets": {}, "action_results": {}, "error": "[hosts] has no buckets"})
    );
}

#[test]
fn the_answer_has_the_buckets_that_fired() {
    let monitor = over_buckets("params.c > 1", &action("m", &json!({})));
    let found = found(&monitor, Ok(hosts(&[("a", 1), ("b", 2)])));
    let mut outcome = judge(&found, &[]);
    outcome.messages[0].fate = Fate::Sent(NOW, None);
    outcome.settle();
    let answer = found.answer(&[outcome]);
    assert_eq!(
        answer["input_results"]["results"][0]["aggregations"]["t1"],
        json!({"parent_bucket_path": "hosts", "bucket_indices": [1]})
    );
    let trigger = &answer["trigger_results"]["t1"];
    assert_eq!(
        trigger["agg_result_buckets"],
        json!({"b": {"agg_alert_content": {
            "parent_bucket_path": "hosts",
            "bucket_keys": ["b"],
            "bucket": {"key": "b", "doc_count": 2},
        }}})
    );
    assert_eq!(
        trigger["action_results"]["b"]["a1"]["output"]["message"],
        "m"
    );
}

/// A template that never ends.
fn endless() -> String {
    let (open, close) = ("{{#ctx.results.0.list}}", "{{/ctx.results.0.list}}");
    format!("{}x{}", open.repeat(40), close.repeat(40))
}

#[rstest]
#[case::text(json!({}), &endless())]
#[case::subject(json!({"subject_template": {"source": endless()}}), "m")]
fn a_message_that_is_too_long_is_not_sent(#[case] more: Value, #[case] text: &str) {
    let monitor = over_results("true", &action(text, &more));
    let found = found(&monitor, Ok(json!({"list": [1, 2]})));
    let outcome = judge(&found, &[]);
    assert_eq!(
        outcome.messages[0].fate,
        Fate::Failed(
            NOW,
            "the template writes more than 1000000 parts or 1048576 bytes".to_owned()
        )
    );
    assert_eq!(outcome.alerts.len(), 1);
}

#[test]
fn the_messages_of_a_run_have_a_limit_together() {
    let mut monitor = over_results("true", &action("{{ctx.results.0.text}}", &json!({})));
    let action = monitor.triggers[0].actions[0].clone();
    monitor.triggers[0].actions = vec![action; 20];
    let text = "x".repeat(LONGEST);
    let mut outcome = judge(&found(&monitor, Ok(json!({"text": text}))), &[]);
    let ready = |message: &&Message| message.fate == Fate::Ready;
    assert_eq!(outcome.messages.iter().filter(ready).count(), 16);

    // The answer has each once more.
    for message in &mut outcome.messages {
        message.fate = Fate::Sent(NOW, None);
        message.text.clone_from(&text);
    }
    let mut room = 2 * LONGEST;
    let shown: Vec<bool> = outcome.messages[..3]
        .iter()
        .map(|message| message.render(&mut room)["output"]["message"].is_string())
        .collect();
    assert_eq!(shown, [true, true, false]);
}

#[rstest]
#[case::a_message_for_each(50, 50)]
#[case::one_for_all(51, 1)]
fn many_buckets_get_one_message(#[case] buckets: usize, #[case] messages: usize) {
    let monitor = over_buckets("params.c > 1", &action("m", &json!({})));
    let names: Vec<String> = (0..buckets).map(|name| name.to_string()).collect();
    let counts: Vec<(&str, u64)> = names.iter().map(|name| (name.as_str(), 2)).collect();
    let outcome = judge(&found(&monitor, Ok(hosts(&counts))), &[]);
    let about = outcome.messages.iter().map(|message| message.about.len());
    assert_eq!(
        (outcome.messages.len(), about.sum::<usize>()),
        (messages, buckets)
    );
}

#[rstest]
#[case::as_many_as_there_can_be(MAX_ALERTS, true)]
#[case::more(MAX_ALERTS + 1, false)]
fn a_monitor_has_only_so_many_alerts(#[case] buckets: usize, #[case] fits: bool) {
    let monitor = over_buckets("params.c > 1", &action("m", &json!({})));
    let names: Vec<String> = (0..buckets).map(|name| name.to_string()).collect();
    let counts: Vec<(&str, u64)> = names.iter().map(|name| (name.as_str(), 2)).collect();
    let outcome = judge(&found(&monitor, Ok(hosts(&counts))), &[]);
    let expected = if fits {
        (buckets, None)
    } else {
        let why = "the monitor would have more than 10000 alerts";
        (0, Some(why.to_owned()))
    };
    assert_eq!((outcome.alerts.len(), outcome.error), expected);
}
