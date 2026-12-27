//! The action `shrink`: what it asks the node's API, and what it makes of the answers.

use rstest::rstest;

use super::{actions::*, *};
use crate::{
    alias::Alias,
    ism::{calls::Refused, managed::Managed},
    settings::IndexSettings,
};

const PREPARE: &str = "attempt_move_shards_step";
const START: &str = "attempt_shrink_step";
const WAIT: &str = "wait_for_shrink_step";

fn is(step: &str, status: &str, text: &str) -> [String; 3] {
    [step, status, text].map(str::to_owned)
}

fn refused(status: u16, reason: &str) -> Result<Value, Refused> {
    Err(Refused {
        status,
        reason: reason.to_owned(),
    })
}

fn green() -> Value {
    json!({"status": "green"})
}

fn four_shards(index: &mut IndexMeta) {
    index.settings.number_of_shards = 4;
    index.settings.number_of_replicas = 1;
}

/// `logs-1` of four shards under a policy that shrinks it as `body` says.
fn shrinking(body: &Value) -> Case {
    case(&json!([{"shrink": body}]), four_shards)
}

fn properties(managed: &Managed) -> Value {
    managed.explain("logs-1", false)["action"]["action_properties"].clone()
}

#[test]
fn an_index_is_copied_and_takes_writes_again() {
    let case = shrinking(&json!({
        "num_new_shards": 2,
        "target_index_name_template": {"source": "{{ctx.index}}-{{size}}", "params": {"size": "small"}},
        "aliases": [{"a": {"routing": "1"}}],
    }));
    let copy = json!({"shrink_action_properties": {
        "target_index_name": "logs-1-small", "target_num_shards": 2
    }});

    *case.answers.borrow_mut() = vec![Ok(green()), Ok(json!({}))];
    let text = "The index takes no more writes and can be shrunk to logs-1-small.";
    assert_eq!(case.run(), is(PREPARE, "completed", text));
    assert_eq!(properties(&case.managed()), copy);
    *case.answers.borrow_mut() = vec![Ok(json!({"task": "n:7"}))];
    let text = "Shrink started. logs-1-small currently being populated.";
    assert_eq!(case.run(), is(START, "completed", text));
    *case.answers.borrow_mut() = vec![Ok(json!({"completed": false}))];
    let text = "Shrink delayed because logs-1-small shards not in started state.";
    assert_eq!(case.run(), is(WAIT, "condition_not_met", text));
    *case.answers.borrow_mut() = vec![Ok(json!({"completed": true})), Ok(json!({}))];
    let text = "Shrink finished successfully.";
    assert_eq!(case.run(), is(WAIT, "completed", text));

    assert_eq!(properties(&case.managed()), copy);
    assert_eq!(
        *case.asked.borrow(),
        [
            json!(["ann", "GET /_cluster/health/logs-1", null]),
            json!(["ann", "PUT /logs-1/_settings", {"index.blocks.write": true}]),
            json!([
                "ann",
                "POST /logs-1/_shrink/logs-1-small?wait_for_completion=false",
                {"settings": {"index.number_of_shards": 2}, "aliases": {"a": {"routing": "1"}}}
            ]),
            json!(["ann", "GET /_tasks/n:7", null]),
            json!(["ann", "GET /_tasks/n:7", null]),
            json!(["ann", "PUT /logs-1/_settings", {"index.blocks.write": null}]),
        ]
    );
}

#[rstest]
#[case::one_shard(
    1,
    "Source index only has one primary shard. Skip this shrink execution."
)]
#[case::few_enough(
    2,
    "Source index already has target number of shards. Skip this shrink execution."
)]
fn an_index_of_few_shards_stays_as_it_is(#[case] shards: u32, #[case] text: &str) {
    let actions = json!([{"shrink": {"num_new_shards": 2, "force_unsafe": true}}]);
    let case = case(&actions, |index| {
        index.settings.number_of_shards = shards;
        index.settings.number_of_replicas = 0;
    });
    *case.answers.borrow_mut() = vec![Ok(green())];
    assert_eq!(case.run(), is(WAIT, "completed", text));
    // The policy goes on.
    case.run();
    assert!(case.managed().policy_completed);
}

#[test]
fn an_index_that_is_not_green_waits() {
    let case = shrinking(&json!({"num_new_shards": 1}));
    *case.answers.borrow_mut() = vec![Ok(json!({"status": "yellow"})), Ok(green()), Ok(json!({}))];
    let text = "Shrink action cannot continue as the index is not green.";
    assert_eq!(case.run(), is(PREPARE, "condition_not_met", text));
    let text = "The index takes no more writes and can be shrunk to logs-1_shrunken.";
    assert_eq!(case.run(), is(PREPARE, "completed", text));
}

#[rstest]
#[case::exists(
    json!({"num_new_shards": 1, "target_index_name_template": "logs-1"}),
    vec![Ok(green())],
    "Shrink failed because logs-1 already exists.",
    Some("Shrink failed because logs-1 already exists.")
)]
#[case::no_name(
    json!({"num_new_shards": 1, "target_index_name_template": "BAD"}),
    vec![Ok(green())],
    "Shrink action failed due to initial moving shards failure.",
    Some("Invalid index name [BAD], must be lowercase")
)]
#[case::not_allowed(
    json!({"num_new_shards": 1}),
    vec![refused(403, "no permissions")],
    "Shrink action failed due to initial moving shards failure.",
    Some("no permissions")
)]
#[case::not_blocked(
    json!({"num_new_shards": 1}),
    vec![Ok(green()), refused(403, "blocked")],
    "Shrink action failed because shard settings could not be updated.",
    Some("blocked")
)]
fn an_index_that_cannot_be_shrunk_says_why(
    #[case] body: Value,
    #[case] answers: Vec<Result<Value, Refused>>,
    #[case] text: &str,
    #[case] cause: Option<&str>,
) {
    let case = shrinking(&body);
    *case.answers.borrow_mut() = answers;
    assert_eq!(case.run(), is(PREPARE, "failed", text));
    assert_eq!(
        case.managed().info.get("cause").and_then(Value::as_str),
        cause
    );
    assert_eq!(case.managed().consumed_retries, 1);
    assert_eq!(properties(&case.managed()), Value::Null);
}

#[test]
fn an_index_without_replicas_is_only_shrunk_by_force() {
    let actions = json!([{"shrink": {"num_new_shards": 1}}]);
    let case = case(&actions, |index| {
        index.settings.number_of_shards = 4;
        index.settings.number_of_replicas = 0;
    });
    *case.answers.borrow_mut() = vec![Ok(green())];
    let text = "Shrink failed because index has no replicas and force_unsafe is not set to true.";
    assert_eq!(case.run(), is(PREPARE, "failed", text));
}

/// Runs the action to its start, which `answers` answer, and once more when they let it.
fn failing(answers: Vec<Result<Value, Refused>>) -> Case {
    let case = shrinking(&json!({"num_new_shards": 1}));
    *case.answers.borrow_mut() = vec![Ok(green()), Ok(json!({}))];
    case.run();
    case.asked.borrow_mut().clear();
    *case.answers.borrow_mut() = answers;
    case
}

#[test]
fn a_copy_that_does_not_start_lifts_the_block_and_starts_over() {
    let case = failing(vec![
        refused(400, "no"),
        Ok(json!({})),
        refused(500, "later"),
    ]);
    let text = "Shrink failed when sending shrink request.";
    assert_eq!(case.run(), is(START, "failed", text));
    assert_eq!(case.managed().info["cause"], "no");
    let lifted = json!(["ann", "PUT /logs-1/_settings", {"index.blocks.write": null}]);
    assert_eq!(case.asked.borrow()[1], lifted);
    assert_eq!(case.run()[0], PREPARE);
}

#[rstest]
#[case::failed(Ok(json!({"completed": true, "error": {"reason": "disk full"}})), "disk full", 1)]
#[case::not_told(refused(403, "no permissions"), "no permissions", 1)]
#[case::forgotten(refused(404, "gone"), "The node stopped before the copy was made.", 2)]
fn a_copy_that_fails_lifts_the_block(
    #[case] answer: Result<Value, Refused>,
    #[case] cause: &str,
    #[case] asked: usize,
) {
    let case = failing(vec![
        Ok(json!({"task": "n:7"})),
        answer,
        Ok(json!({})),
        Ok(json!({})),
    ]);
    assert_eq!(case.run()[..2], [START, "completed"]);
    let text = "Shrink failed while waiting for logs-1_shrunken shards to start.";
    assert_eq!(case.run(), is(WAIT, "failed", text));
    assert_eq!(case.managed().info["cause"], cause);
    let lifted = json!(["ann", "PUT /logs-1/_settings", {"index.blocks.write": null}]);
    assert_eq!(case.asked.borrow()[1 + asked], lifted);
    assert_eq!(properties(&case.managed()), Value::Null);
}

/// The node started again after the copy was whole.
#[test]
fn a_copy_that_is_there_needs_no_task() {
    let case = failing(vec![
        Ok(json!({"task": "n:7"})),
        refused(404, "gone"),
        Ok(json!({})),
    ]);
    case.run();
    let made = IndexMeta::new("logs-1_shrunken").unwrap();
    case.engine.catalog().create(made).unwrap();
    let text = "Shrink finished successfully.";
    assert_eq!(case.run(), is(WAIT, "completed", text));
}

/// `a` with a filter goes to the copy, `b` is on both.
#[test]
fn the_copy_takes_the_aliases_over() {
    let actions = json!([{"shrink": {"num_new_shards": 1, "switch_aliases": true}}]);
    let alias = |write| Alias {
        is_write_index: write,
        filter: write.map(|_| json!({"term": {"k": "x"}})),
        ..Alias::default()
    };
    let case = case(&actions, |index| {
        four_shards(index);
        index.aliases.insert("a".to_owned(), alias(Some(true)));
        index.aliases.insert("b".to_owned(), alias(None));
    });
    *case.answers.borrow_mut() = vec![Ok(green()), Ok(json!({})), Ok(json!({"task": "n:7"}))];
    case.run();
    case.run();
    let mut made = IndexMeta::new("logs-1_shrunken").unwrap();
    made.aliases.insert("b".to_owned(), alias(None));
    case.engine.catalog().create(made).unwrap();
    case.asked.borrow_mut().clear();

    let done = || Ok(json!({"completed": true}));
    *case.answers.borrow_mut() = vec![done(), refused(400, "no"), Ok(json!({}))];
    let text = "Shrink failed due to aliases switch failure.";
    assert_eq!(case.run(), is(WAIT, "failed", text));
    assert_eq!(case.managed().info["cause"], "no");
    assert_eq!(
        case.asked.borrow()[1],
        json!(["ann", "POST /_aliases", {"actions": [
            {"remove": {"index": "logs-1", "alias": "a"}},
            {"add": {
                "index": "logs-1_shrunken", "alias": "a",
                "is_write_index": true, "filter": {"term": {"k": "x"}}
            }},
            {"remove": {"index": "logs-1", "alias": "b"}},
        ]}])
    );
}

#[test]
fn a_block_of_the_user_stays() {
    let case = case(
        &json!([{"shrink": {"num_new_shards": 1}}]),
        |index: &mut IndexMeta| {
            four_shards(index);
            let blocked = IndexSettings::parse(&json!({"blocks": {"write": true}}));
            index.settings.blocks = blocked.unwrap().blocks;
        },
    );
    *case.answers.borrow_mut() = vec![Ok(green()), Ok(json!({"task": "n:7"}))];
    assert_eq!(case.run()[1], "completed");
    case.run();
    *case.answers.borrow_mut() = vec![Ok(json!({"completed": true}))];
    assert_eq!(case.run()[..2], [WAIT, "completed"]);
    let asked = case.asked.borrow();
    let paths = asked.iter().map(|asked| asked[1].as_str().unwrap());
    assert!(
        !paths.clone().any(|path| path.contains("_settings")),
        "{asked:?}"
    );
}
