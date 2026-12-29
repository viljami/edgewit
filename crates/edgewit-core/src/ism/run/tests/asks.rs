//! The actions that change aliases and settings, and those that ask the API or a channel: `alias`, `allocation`,
//! `notification`, `rollup` and `transform`.

use rstest::rstest;

use super::{actions::*, *};
use crate::ism::calls::Refused;

fn is(step: &str, status: &str, text: &str) -> [String; 3] {
    [step, status, text].map(str::to_owned)
}

fn refused(status: u16, reason: &str) -> Result<Value, Refused> {
    Err(Refused {
        status,
        reason: reason.to_owned(),
    })
}

#[test]
fn an_alias_action_adds_and_removes_in_one_change() {
    let actions = json!([
        {"alias": {"actions": [{"add": {"aliases": ["a", "b"], "routing": "1", "is_write_index": true}}]}},
        {"alias": {"actions": [{"remove": {"alias": "a"}}, {"add": {"alias": "c", "filter": {"term": {"k": "x"}}}}]}},
    ]);
    let case = case(&actions, |_| {});
    let done = is("attempt_alias", "completed", "Successfully updated alias");
    assert_eq!(case.run(), done);
    let aliases = case.index().aliases;
    assert_eq!(aliases["b"].is_write_index, Some(true));
    assert_eq!(aliases["b"].index_routing.as_deref(), Some("1"));
    assert_eq!(case.run(), done);
    let aliases = case.index().aliases;
    assert_eq!(aliases.keys().collect::<Vec<_>>(), ["b", "c"]);
    assert_eq!(aliases["c"].filter, Some(json!({"term": {"k": "x"}})));
}

#[test]
fn a_failed_alias_action_changes_nothing_and_says_what_it_was() {
    let changes = json!([
        {"add": {"aliases": ["a", "b"], "filter": {"term": {"k": 1}}, "routing": "1", "search_routing": "2"}},
        {"remove": {"alias": "missing", "must_exist": true}},
    ]);
    let actions = json!([{"retry": {"count": 0}, "alias": {"actions": changes}}]);
    let case = case(&actions, |_| {});
    let [step, status, _] = case.run();
    assert_eq!([step, status], ["attempt_alias", "failed"]);
    let managed = case.managed();
    assert_eq!(
        managed.info["message"],
        "Failed to update alias [index=logs-1] for actions: [actions=[\
         AliasActions[type=ADD,indices=[logs-1],aliases=[a, b],filter={\"term\":{\"k\":1}},routing=1,indexRouting=1,\
         searchRouting=2,writeIndex=null,mustExist=null], \
         AliasActions[type=REMOVE,indices=[logs-1],aliases=[missing],filter=null,routing=null,indexRouting=null,\
         searchRouting=null,writeIndex=null,mustExist=true]]]"
    );
    assert_eq!(managed.info["cause"], "aliases [missing] missing");
    assert!(managed.failed);
    assert!(case.index().aliases.is_empty());
}

#[test]
fn an_allocation_action_sets_where_the_shards_may_be() {
    let actions = json!([
        {"allocation": {"require": {"box": "warm"}, "include": {"zone": "a,b"}, "exclude": {"_name": "n1"}}}
    ]);
    let step = "attempt_allocation";
    let failing = case(&actions, without_changes);
    let text = "Failed to update allocation setting";
    assert_eq!(failing.run(), is(step, "failed", text));

    let case = case(&actions, |_| {});
    let text = "Successfully updated allocation setting";
    assert_eq!(case.run(), is(step, "completed", text));
    let placed = case.index().settings.routing_allocation;
    let placed: Vec<_> = placed
        .iter()
        .map(|(key, value)| format!("{key}={value}"))
        .collect();
    assert_eq!(
        placed,
        ["exclude._name=n1", "include.zone=a,b", "require.box=warm"]
    );
}

#[test]
fn a_notification_is_sent_again_until_it_arrives() {
    let template =
        json!({"source": "{{ctx.index}} in {{ctx.state.name}} {{p}}", "params": {"p": 1}});
    let actions = json!([{"notification": {"channel": {"id": "c"}, "message_template": template}}]);
    let case = case(&actions, |_| {});
    *case.answers.borrow_mut() = vec![refused(500, "no answer"), Ok(Value::Null)];
    let step = "attempt_notification";
    let failed = is(step, "failed", "Failed to send notification");
    assert_eq!(case.run(), failed);
    assert_eq!(case.managed().info["cause"], "no answer");
    let done = is(step, "completed", "Successfully sent notification");
    assert_eq!(case.run(), done);
    let sent = json!([
        "Index Management-ISM-Notification Action",
        {"channel": "c"},
        "logs-1 in only 1"
    ]);
    assert_eq!(*case.asked.borrow(), [sent.clone(), sent]);
}

#[test]
fn a_notification_whose_template_is_broken_is_not_sent() {
    let actions =
        json!([{"notification": {"channel": {"id": "c"}, "message_template": {"source": "{{#x"}}}]);
    let case = case(&actions, |_| {});
    let failed = is(
        "attempt_notification",
        "failed",
        "Failed to send notification",
    );
    assert_eq!(case.run(), failed);
    assert!(case.asked.borrow().is_empty());
}

/// A rollup and a transform of `logs-1`.
fn jobs() -> Value {
    json!([
        {"rollup": {"ism_rollup": {
            "description": "d", "target_index": "r_{{ctx.index}}", "page_size": 10,
            "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}],
            "metrics": []
        }}},
        {"transform": {"ism_transform": {
            "description": "d", "target_index": "t_{{ctx.index}}", "page_size": 10,
            "groups": [{"terms": {"source_field": "k"}}], "aggregations": {}
        }}},
    ])
}

/// What `_explain` answers for the last job, whose metadata is `metadata` under `key`.
fn explained(case: &Case, key: &str, metadata: &Value) {
    let id = case.managed().job_id.unwrap();
    let answer = json!({id: {"metadata_id": "m", key: metadata}});
    case.answers.borrow_mut().push(Ok(answer));
}

#[test]
fn a_job_is_made_and_waited_for() {
    let case = case(&jobs(), |_| {});
    for (name, title, target, path) in [
        ("rollup", "Rollup", "r_logs-1", "/_plugins/_rollup/jobs"),
        (
            "transform",
            "Transform",
            "t_{{ctx.index}}",
            "/_plugins/_transform",
        ),
    ] {
        let (attempt, wait) = (
            format!("attempt_create_{name}"),
            format!("wait_for_{name}_completion"),
        );
        let key = format!("{name}_metadata");
        case.answers.borrow_mut().push(Ok(json!({})));
        let made = case.run();
        let id = case.managed().job_id.unwrap();
        let text = format!("Successfully created the {name} job [{id}]");
        assert_eq!(made, is(&attempt, "completed", &text));
        let shown = &case.managed().explain("logs-1", false)["action"]["action_properties"];
        let expected = if name == "rollup" {
            json!({"rollup_id": id})
        } else {
            json!({"transform_action_properties": {"transform_id": id}})
        };
        assert_eq!(*shown, expected);

        let asked = case.asked.borrow_mut().remove(0);
        assert_eq!(asked[0], "ann");
        assert_eq!(asked[1], format!("PUT {path}/{id}"));
        let job = &asked[2][name];
        assert_eq!(job["source_index"], "logs-1");
        assert_eq!(job["target_index"], target);
        assert_eq!([&job["enabled"], &job["continuous"]], [true, false]);
        let now = case.now.get();
        assert_eq!(
            job["schedule"],
            json!({"interval": {"start_time": now, "period": 1, "unit": "Minutes"}})
        );

        let text = format!("{title} job [{id}] is still processing");
        for metadata in [
            json!(null),
            json!({"status": "init"}),
            json!({"status": "started"}),
        ] {
            explained(&case, &key, &metadata);
            assert_eq!(case.run(), is(&wait, "condition_not_met", &text));
        }
        explained(&case, &key, &json!({"status": "finished"}));
        let text = format!("{title} job [{id}] completed");
        assert_eq!(case.run(), is(&wait, "completed", &text));
        let asked = std::mem::take(&mut *case.asked.borrow_mut());
        assert_eq!(
            asked,
            vec![json!(["ann", format!("GET {path}/{id}/_explain"), null]); 4]
        );
    }
}

#[rstest]
#[case::failed(json!({"status": "failed", "failure_reason": "too big"}), "too big")]
#[case::without_reason(json!({"status": "failed", "failure_reason": null}), "null")]
#[case::stopped(json!({"status": "stopped"}), "Rollup job was stopped")]
fn a_failed_job_is_started_again(#[case] metadata: Value, #[case] cause: &str) {
    let case = case(&jobs(), |_| {});
    case.answers.borrow_mut().push(Ok(json!({})));
    case.run();
    let id = case.managed().job_id.unwrap();
    explained(&case, "rollup_metadata", &metadata);
    let text = format!("Rollup job [{id}] failed");
    assert_eq!(
        case.run(),
        is("wait_for_rollup_completion", "failed", &text)
    );
    let managed = case.managed();
    assert_eq!(managed.info["cause"], cause);
    assert_eq!(
        managed.explain("logs-1", false)["action"]["action_properties"],
        json!({"rollup_id": id, "has_rollup_failed": true})
    );

    case.asked.borrow_mut().clear();
    *case.answers.borrow_mut() = vec![refused(409, "exists"), refused(500, "busy")];
    let text = format!("Failed to start the rollup job [{id}]");
    assert_eq!(case.run(), is("attempt_create_rollup", "failed", &text));
    *case.answers.borrow_mut() = vec![refused(409, "exists"), Ok(json!({}))];
    let text = format!("Successfully restarted the rollup job [{id}]");
    assert_eq!(case.run(), is("attempt_create_rollup", "completed", &text));
    let start = format!("POST /_plugins/_rollup/jobs/{id}/_start");
    assert_eq!(case.asked.borrow()[1], json!(["ann", start, null]));
    assert!(case.managed().failed_job.is_none());
}

#[test]
fn a_rollup_that_is_there_already_is_left_alone() {
    let case = case(&jobs(), |_| {});
    *case.answers.borrow_mut() = vec![refused(409, "exists")];
    assert_eq!(case.run(), is("attempt_create_rollup", "completed", ""));
    let id = case.managed().job_id.unwrap();
    let text = format!("Rollup job [{id}] already exists, skipping creation [index=logs-1]");
    assert_eq!(json!(case.managed().info), json!({"info": text}));
    // It is waited for as one that was made now.
    case.answers.borrow_mut().push(refused(404, "gone"));
    let text = format!("Failed to get the status of rollup job [{id}]");
    assert_eq!(
        case.run(),
        is("wait_for_rollup_completion", "failed", &text)
    );
    assert_eq!(case.managed().info["cause"], "gone");
}

#[test]
fn a_job_that_cannot_be_made_says_why() {
    let case = case(&jobs(), |_| {});
    case.answers.borrow_mut().push(refused(400, "bad mapping"));
    let made = case.run();
    let id = case.managed().job_id.unwrap();
    let text = format!("Failed to create the rollup job [{id}]");
    assert_eq!(made, is("attempt_create_rollup", "failed", &text));
    assert_eq!(case.managed().info["cause"], "bad mapping");
}

#[rstest]
#[case::the_same("logs-1", None, "Your source and target index cannot be the same")]
#[case::as_templates(
    "{{ctx.index}}",
    None,
    "Source and target indices must be different: logs-1"
)]
#[case::other_source(
    "{{ctx.source_index}}",
    Some("other"),
    "Source and target indices must be different: other"
)]
#[case::empty("{{ctx.nothing}}", None, "Resolved target_index cannot be empty")]
#[case::empty_source("t", Some("{{ctx.nothing}}"), "Resolved source_index cannot be empty")]
fn a_rollup_needs_two_indices(
    #[case] target: &str,
    #[case] source: Option<&str>,
    #[case] cause: &str,
) {
    let mut actions = jobs();
    let job = &mut actions[0]["rollup"]["ism_rollup"];
    job["target_index"] = json!(target);
    if let Some(source) = source {
        job["source_index"] = json!(source);
    }
    let case = case(&actions, |_| {});
    let text = "Failed to validate resolved indices for rollup job";
    assert_eq!(case.run(), is("attempt_create_rollup", "failed", text));
    assert_eq!(case.managed().info["cause"], cause);
    let properties = &case.managed().explain("logs-1", false)["action"]["action_properties"];
    assert_eq!(*properties, json!({}));
}

#[test]
fn a_step_keeps_the_time_when_it_started_until_it_is_completed() {
    let case = case(&jobs(), |_| {});
    let started = || case.managed().step.unwrap().start_time;
    case.answers.borrow_mut().push(refused(500, "busy"));
    case.run();
    let attempt = started();
    case.answers.borrow_mut().push(Ok(json!({})));
    assert_eq!(case.run()[1], "completed");
    assert_eq!(started(), attempt);

    explained(&case, "rollup_metadata", &json!({"status": "started"}));
    case.run();
    let wait = started();
    assert_eq!(wait, case.now.get());
    explained(&case, "rollup_metadata", &json!({"status": "finished"}));
    assert_eq!(case.run()[1], "completed");
    assert_eq!(started(), wait);
}
