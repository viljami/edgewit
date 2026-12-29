//! The actions of a state, one run of ISM after the other: their steps, what they do to the index, and their retries.

use std::{cell::Cell, collections::BTreeMap};

use tempfile::TempDir;

use super::*;
use crate::{
    alias::Alias,
    data_stream::Backing,
    ism::{calls::Refused, history::History, notification::Target},
    settings::{Level, Update},
};

/// The index `logs-1` under a policy of one state. Its force merges go as `merges` says, in this order, and `answers`
/// are for what it asks the API and the channels.
pub(in crate::ism) struct Case {
    pub engine: Engine,
    pub index: IndexMeta,
    pub now: Cell<i64>,
    merges: RefCell<Vec<Merge>>,
    pub answers: RefCell<Vec<Result<Value, Refused>>>,
    /// What was asked: the user, the request or address, and the body or text.
    pub asked: RefCell<Vec<Value>>,
    /// What the history got.
    pub history: RefCell<Vec<Value>>,
    _dir: TempDir,
}

impl Merges for Case {
    fn merge(&self, name: &str, segments: u32) -> Merge {
        assert_eq!((name, segments), ("logs-1", 1));
        self.merges.borrow_mut().remove(0)
    }
}

impl Calls for Case {
    fn call(
        &self,
        user: Option<&Value>,
        method: &str,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Refused> {
        let asked = json!([user, format!("{method} {path}"), body]);
        self.asked.borrow_mut().push(asked);
        self.answers.borrow_mut().remove(0)
    }
}

impl Channels for Case {
    fn notify(&self, to: &Target, title: &str, text: &str) -> Result<(), String> {
        self.asked.borrow_mut().push(json!([title, to, text]));
        let answer = self.answers.borrow_mut().remove(0);
        answer.map(|_| ()).map_err(|refused| refused.reason)
    }
}

impl History for Case {
    fn keep(&self, steps: &[Value]) -> Result<(), String> {
        assert!(!steps.is_empty(), "nothing to keep");
        self.history.borrow_mut().extend_from_slice(steps);
        Ok(())
    }
}

impl Snapshots for Case {
    fn create(&self, _: &str, _: &str, _: &Value) -> Result<(), String> {
        unreachable!("the policies have no snapshot")
    }

    fn list(&self, _: &str) -> Result<Vec<Listed>, String> {
        unreachable!("the policies have no snapshot")
    }

    fn delete(&self, _: &str, _: &[String]) -> Result<(), String> {
        unreachable!("the policies have no snapshot")
    }
}

impl Disks for Case {
    fn storage(&self) -> Result<Vec<Storage>, String> {
        unreachable!("the policies have no disk budget")
    }
}

/// `logs-1` as `prepare` leaves it, once a policy with `actions` is loaded for it.
pub(in crate::ism) fn case(actions: &Value, prepare: impl FnOnce(&mut IndexMeta)) -> Case {
    under(
        &json!({"states": [{"name": "only", "actions": actions}]}),
        prepare,
    )
}

/// Stores the policy `id` of the user `ann` with `parts` as it has them, starting in its first state.
pub(in crate::ism) fn store(engine: &Engine, id: &str, parts: &Value) {
    let mut body = parts.clone();
    body["description"] = json!("d");
    body["default_state"] = parts["states"][0]["name"].clone();
    let body = json!({"policy": body}).to_string();
    let mut policy = Policy::parse(id, body.as_bytes(), 0).unwrap();
    policy.user = Some(json!("ann"));
    engine.ism().put(policy, None).unwrap();
}

/// `logs-1` as `prepare` leaves it, once the policy `p` with `parts` is loaded for it.
pub(in crate::ism) fn under(parts: &Value, prepare: impl FnOnce(&mut IndexMeta)) -> Case {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut index = IndexMeta::new("logs-1").unwrap();
    index.creation_date = u64::try_from(NOW).unwrap();
    prepare(&mut index);
    engine.catalog().create(index.clone()).unwrap();
    store(&engine, "p", parts);
    engine.ism().add(std::slice::from_ref(&index), "p").unwrap();
    let case = Case {
        engine,
        index,
        now: Cell::new(NOW),
        merges: RefCell::default(),
        answers: RefCell::default(),
        asked: RefCell::default(),
        history: RefCell::default(),
        _dir: dir,
    };
    let loaded = case.run();
    assert_eq!(loaded, ["", "", "Successfully initialized policy: p"]);
    case
}

/// Refuses every change of the settings.
pub(in crate::ism) fn without_changes(index: &mut IndexMeta) {
    let block = Update::from_body(br#"{"index.blocks.metadata": true}"#).unwrap();
    index.update_settings(&block).unwrap();
}

/// Rolls over by the alias `write`, which writes to this index.
pub(in crate::ism) fn writes(index: &mut IndexMeta) {
    index.settings.rollover_alias = Some("write".to_owned());
    let alias = Alias {
        is_write_index: Some(true),
        ..Alias::default()
    };
    index.aliases.insert("write".to_owned(), alias);
}

impl Case {
    /// Runs ISM a second later, or once a step that failed may be tried again: the step, its status and the message,
    /// without the name of the index.
    pub fn run(&self) -> [String; 3] {
        let tries = self.managed().consumed_retries;
        self.run_after(if tries > 0 { 1000 << 9 } else { 1000 })
    }

    /// Runs ISM so many milliseconds later: as [`Self::run`].
    pub fn run_after(&self, millis: i64) -> [String; 3] {
        self.now.set(self.now.get() + millis);
        assert_eq!(run_all(&self.engine, self.now.get(), self), [""; 0]);
        let managed = self.managed();
        let (step, status) = managed
            .step
            .map_or_else(Default::default, |step| (step.name, step.status));
        let text = managed.info.get("message").and_then(Value::as_str);
        let text = text.unwrap_or_default();
        [step, status, text.replace(" [index=logs-1]", "")]
    }

    pub fn managed(&self) -> Managed {
        self.engine.ism().managed(&self.index).unwrap().unwrap()
    }

    pub fn index(&self) -> IndexMeta {
        self.engine.catalog().get("logs-1").unwrap()
    }

    fn takes_writes(&self) -> bool {
        let catalog = self.engine.catalog();
        catalog.resolve_for("logs-1", Level::Write).is_ok()
    }
}

#[test]
fn the_actions_of_one_step_change_the_index_one_a_run() {
    let actions = json!([
        {"read_only": {}},
        {"read_write": {}},
        {"replica_count": {"number_of_replicas": 2}},
        {"index_priority": {"priority": 7}},
        {"close": {}},
        {"open": {}}
    ]);
    let case = case(&actions, |_| {});
    let done = |step: &str, text: &str| [step, "completed", text].map(str::to_owned);

    let text = "Successfully set index to read-only";
    assert_eq!(case.run(), done("set_read_only", text));
    assert!(!case.takes_writes());
    let text = "Successfully set index to read-write";
    assert_eq!(case.run(), done("set_read_write", text));
    assert!(case.takes_writes());
    let text = "Successfully set number_of_replicas to 2";
    assert_eq!(case.run(), done("attempt_set_replica_count", text));
    assert_eq!(case.index().settings.number_of_replicas, 2);
    let text = "Successfully set index priority to 7";
    assert_eq!(case.run(), done("attempt_set_index_priority", text));
    let priority = case.index().settings.without_effect;
    assert_eq!(
        priority.get("index.priority").map(String::as_str),
        Some("7")
    );
    assert_eq!(
        case.run(),
        done("attempt_close", "Successfully closed index")
    );
    assert!(case.index().closed);
    assert_eq!(
        case.run(),
        done("attempt_open", "Successfully opened index")
    );
    assert!(!case.index().closed);
}

#[test]
fn a_failed_action_is_tried_again_as_often_as_it_may() {
    let action = json!([{"replica_count": {"number_of_replicas": 2}, "retry": {"count": 1}}]);
    let case = case(&action, without_changes);
    let text = "Failed to set number_of_replicas to 2";
    let failed = ["attempt_set_replica_count", "failed", text].map(str::to_owned);
    for (consumed, over) in [(1, false), (1, true), (1, true)] {
        assert_eq!(case.run(), failed);
        let managed = case.managed();
        let action = managed.action.expect("an action").failed;
        assert_eq!(
            (managed.consumed_retries, managed.failed, action),
            (consumed, over, over)
        );
        let why = managed.info["cause"].as_str().unwrap_or_default();
        assert!(why.contains("blocked by"), "{why}");
    }
}

#[test]
fn a_force_merge_stops_the_writes_and_waits_for_its_end() {
    let merge = json!([{"force_merge": {"max_num_segments": 1}}, {"close": {}}]);
    let case = case(&merge, |_| {});
    let slow = || Merge::Failed("slow".to_owned());
    *case.merges.borrow_mut() = vec![slow(), Merge::Running, Merge::Running, slow(), Merge::Done];
    let steps = [
        (
            "attempt_set_read_only",
            "completed",
            "Successfully set index to read-only",
            None,
        ),
        (
            "attempt_call_force_merge",
            "failed",
            "Failed to start force merge",
            Some("slow"),
        ),
        (
            "attempt_call_force_merge",
            "completed",
            "Successfully called force merge",
            None,
        ),
        (
            "wait_for_force_merge",
            "condition_not_met",
            "Waiting for force merge to complete",
            None,
        ),
        (
            "wait_for_force_merge",
            "failed",
            "Failed to force merge",
            Some("slow"),
        ),
        (
            "wait_for_force_merge",
            "completed",
            "Successfully confirmed segments force merged",
            None,
        ),
        (
            "attempt_close",
            "completed",
            "Successfully closed index",
            None,
        ),
    ];
    for (step, status, text, cause) in steps {
        assert_eq!(case.run(), [step, status, text]);
        let info = case.managed().info;
        assert_eq!(info.get("cause").and_then(Value::as_str), cause, "{text}");
        assert!(!case.takes_writes());
    }
}

#[test]
fn a_force_merge_on_an_index_that_takes_no_changes_fails() {
    let case = case(
        &json!([{"force_merge": {"max_num_segments": 1}}]),
        without_changes,
    );
    for _ in 0..2 {
        let text = "Failed to set index to read-only";
        assert_eq!(case.run(), ["attempt_set_read_only", "failed", text]);
    }
    assert_eq!(case.managed().consumed_retries, 2);
}

#[test]
fn an_action_ends_at_its_timeout() {
    let merge = json!([{"force_merge": {"max_num_segments": 1}, "timeout": "2s"}]);
    let case = case(&merge, |_| {});
    *case.merges.borrow_mut() = vec![Merge::Running; 2];
    for _ in 0..3 {
        case.run();
        assert!(!case.managed().failed);
    }
    let ended = ["wait_for_force_merge", "timed_out", "Action timed out"];
    assert_eq!(case.run(), ended);
    let managed = case.managed();
    assert!(managed.failed && managed.action.expect("an action").failed);
}

#[test]
fn a_deleted_index_leaves_no_entry() {
    let case = case(&json!([{"delete": {}}]), |_| {});
    let now = case.now.get() + 1000;
    assert_eq!(run_all(&case.engine, now, &case), [""; 0]);
    assert!(case.engine.catalog().get("logs-1").is_none());
    assert!(case.engine.ism().managed(&case.index).unwrap().is_none());
}

#[test]
fn the_newest_index_of_a_data_stream_is_not_deleted() {
    let newest = case(&json!([{"delete": {}}]), |index| {
        index.data_stream = Some(Backing {
            stream: "logs".to_owned(),
            timestamp_field: "@timestamp".to_owned(),
            aliases: BTreeMap::new(),
        });
    });
    let reason = "Failed to delete index";
    assert_eq!(newest.run(), ["attempt_delete", "failed", reason]);
    assert_eq!(
        newest.managed().info["cause"],
        "index [logs-1] is the write index for data stream [logs] and cannot be deleted"
    );
}

/// The index stays as it was, and so does its action: the next run deletes it once the block is gone.
#[test]
fn a_block_on_deleting_the_index_is_an_error_of_the_run() {
    let blocked = case(&json!([{"delete": {}}]), without_changes);
    let before = blocked.managed();
    let errors = run_all(&blocked.engine, blocked.now.get() + 1000, &blocked);
    assert_eq!(errors.len(), 1, "{errors:?}");
    assert!(errors[0].contains("blocked by"), "{errors:?}");
    assert_eq!(blocked.managed().step, before.step);
}

/// The minutes from one try to the next, as OpenSearch counts them.
#[rstest]
#[case::by_default(json!({"count": 3}), [1, 2, 4])]
#[case::exponential(json!({"count": 3, "backoff": "exponential", "delay": "2m"}), [2, 4, 8])]
#[case::linear(json!({"count": 3, "backoff": "linear", "delay": "2m"}), [2, 4, 6])]
#[case::constant(json!({"count": 3, "backoff": "constant", "delay": "2m"}), [2, 2, 2])]
fn a_failed_action_waits_for_its_next_try(#[case] retry: Value, #[case] minutes: [i64; 3]) {
    let action = json!([{"replica_count": {"number_of_replicas": 2}, "retry": retry}]);
    let case = case(&action, without_changes);
    case.run_after(1000);
    for (tries, minutes) in (1..).zip(minutes) {
        let millis = minutes * 60_000;
        case.run_after(millis - 1);
        let waiting = case.managed();
        assert_eq!((waiting.consumed_retries, waiting.failed), (tries, false));
        assert_eq!(waiting.last_retry_time, Some(case.now.get() - millis + 1));
        case.run_after(1);
        let tried = case.managed();
        let expected = ((tries + 1).min(3), tries == 3);
        assert_eq!((tried.consumed_retries, tried.failed), expected);
    }
}

#[test]
fn only_what_changed_goes_into_the_history() {
    let case = case(&json!([{"close": {}}]), |_| {});
    for _ in 0..4 {
        case.run();
    }
    let steps = case.history.borrow();
    let shown = steps.iter().map(|step| {
        let step = &step["managed_index_meta_data"];
        let name = step["step"]["name"].as_str().unwrap_or_default();
        (name, step["policy_completed"] == true)
    });
    let shown: Vec<_> = shown.collect();
    assert_eq!(shown, [("", false), ("attempt_close", false), ("", true)]);
}
