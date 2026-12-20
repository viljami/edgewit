use std::cell::RefCell;

use serde_json::json;

use super::*;
use crate::sm::store::Metadata;

/// 2026-01-01T00:00:00Z.
const NOW: i64 = 1_767_225_600_000;
const HOUR: i64 = 3_600_000;

/// Snapshots in memory; `fail` makes every call fail.
#[derive(Default)]
struct Fake {
    listed: RefCell<Vec<Listed>>,
    created: RefCell<Vec<(String, String, Value)>>,
    deleted: RefCell<Vec<String>>,
    fail: bool,
}

impl Snapshots for Fake {
    fn create(&self, repository: &str, name: &str, body: &Value) -> Result<(), String> {
        if self.fail {
            return Err("repository is missing".to_owned());
        }
        self.created
            .borrow_mut()
            .push((repository.to_owned(), name.to_owned(), body.clone()));
        Ok(())
    }

    fn list(&self, _repository: &str) -> Result<Vec<Listed>, String> {
        Ok(self.listed.borrow().clone())
    }

    fn delete(&self, _repository: &str, names: &[String]) -> Result<(), String> {
        self.deleted.borrow_mut().extend_from_slice(names);
        Ok(())
    }
}

fn entry(body: &Value) -> Entry {
    let policy = Policy::parse("daily", body, NOW).unwrap();
    Entry {
        meta: Metadata::new(&policy, NOW),
        policy,
        seq_no: 0,
        version: 1,
    }
}

fn creating() -> Entry {
    entry(&json!({
        "creation": {"schedule": {"cron": {"expression": "0 8 * * *", "timezone": "UTC"}}, "time_limit": "1h"},
        "snapshot_config": {"repository": "backups", "indices": "logs-*", "include_global_state": "false",
                            "date_format": "yyyy.MM.dd", "metadata": {"owner": "ops"}}
    }))
}

fn listed(name: &str, state: &str, start_ms: i64, policy: Option<&str>) -> Listed {
    Listed {
        name: name.to_owned(),
        state: state.to_owned(),
        start_ms,
        policy: policy.map(str::to_owned),
    }
}

#[test]
fn a_snapshot_is_started_at_the_trigger_time_and_followed_to_its_end() {
    let fake = Fake::default();
    let mut entry = creating();
    assert_eq!(
        step(&entry, NOW + HOUR, &fake, "abcd1234"),
        entry.meta,
        "not due before 08:00"
    );

    entry.meta = step(&entry, NOW + 8 * HOUR, &fake, "abcd1234");
    let (repository, name, body) = fake.created.borrow()[0].clone();
    assert_eq!(
        (repository.as_str(), name.as_str()),
        ("backups", "daily-2026.01.01-abcd1234")
    );
    assert_eq!(
        body,
        json!({"indices": "logs-*", "include_global_state": "false", "metadata": {"owner": "ops", "sm_policy": "daily"}})
    );
    let workflow = entry.meta.creation.clone().unwrap();
    assert_eq!(workflow.current_state, "CREATING");
    assert_eq!(
        workflow.trigger_time,
        Some(NOW + 32 * HOUR),
        "the next run is set"
    );
    assert_eq!(workflow.started, Some(vec![name.clone()]));
    assert_eq!(
        workflow.latest_execution.as_ref().unwrap().status,
        "IN_PROGRESS"
    );

    fake.listed
        .borrow_mut()
        .push(listed(&name, "IN_PROGRESS", NOW + 8 * HOUR, Some("daily")));
    entry.meta = step(&entry, NOW + 8 * HOUR + 1000, &fake, "x");
    assert_eq!(
        entry.meta.creation.as_ref().unwrap().current_state,
        "CREATING"
    );

    fake.listed.borrow_mut()[0].state = "SUCCESS".to_owned();
    entry.meta = step(&entry, NOW + 8 * HOUR + 2000, &fake, "x");
    let workflow = entry.meta.creation.unwrap();
    assert_eq!(workflow.current_state, "CREATION_START");
    assert_eq!(workflow.started, None);
    let execution = workflow.latest_execution.unwrap();
    assert_eq!(execution.status, "SUCCESS");
    assert_eq!(execution.start_time, NOW + 8 * HOUR);
    assert_eq!(execution.end_time, Some(NOW + 8 * HOUR + 2000));
    assert_eq!(fake.created.borrow().len(), 1, "one snapshot per trigger");
}

#[test]
fn a_snapshot_past_the_time_limit_ends_the_run() {
    let fake = Fake::default();
    let mut entry = creating();
    entry.meta = step(&entry, NOW + 8 * HOUR, &fake, "a");
    let name = fake.created.borrow()[0].1.clone();
    fake.listed
        .borrow_mut()
        .push(listed(&name, "IN_PROGRESS", NOW + 8 * HOUR, Some("daily")));
    entry.meta = step(&entry, NOW + 9 * HOUR + 1, &fake, "b");
    let workflow = entry.meta.creation.unwrap();
    assert_eq!(workflow.current_state, "CREATION_START");
    let execution = workflow.latest_execution.unwrap();
    assert_eq!(execution.status, "TIME_LIMIT_EXCEEDED");
    assert_eq!(
        execution.message.as_deref(),
        Some("Time limit 1h exceeded during snapshot creation step")
    );
}

#[test]
fn a_failed_start_is_retried_three_times_then_given_up() {
    let fake = Fake {
        fail: true,
        ..Fake::default()
    };
    let mut entry = creating();
    let mut now = NOW + 8 * HOUR;
    for left in [3, 2, 1] {
        entry.meta = step(&entry, now, &fake, "a");
        let workflow = entry.meta.creation.as_ref().unwrap();
        assert_eq!(workflow.retry, Some(left));
        assert_eq!(
            workflow.latest_execution.as_ref().unwrap().status,
            "RETRYING"
        );
        assert_eq!(
            workflow.trigger_time,
            Some(now + 60_000),
            "the next attempt a minute later"
        );
        now += 60_000;
    }
    entry.meta = step(&entry, now, &fake, "a");
    let workflow = entry.meta.creation.unwrap();
    let execution = workflow.latest_execution.unwrap();
    assert_eq!(execution.status, "FAILED");
    assert_eq!(execution.cause.as_deref(), Some("repository is missing"));
    assert_eq!(workflow.retry, None);
    assert_eq!(
        workflow.trigger_time,
        Some(NOW + 32 * HOUR),
        "due again at the next scheduled run"
    );
}

#[test]
fn a_stopped_policy_does_nothing() {
    let fake = Fake::default();
    let mut entry = creating();
    entry.policy.enabled = false;
    assert_eq!(step(&entry, NOW + 8 * HOUR, &fake, "a"), entry.meta);
    assert!(fake.created.borrow().is_empty());
}

#[test]
fn deletion_keeps_what_the_condition_keeps() {
    let entry = entry(&json!({
        "deletion": {"schedule": {"cron": {"expression": "0 1 * * *"}},
                     "condition": {"max_age": "2d", "max_count": 4, "min_count": 2},
                     "snapshot_pattern": "manual-*"},
        "snapshot_config": {"repository": "backups"}
    }));
    let deletion = entry.policy.deletion.clone().unwrap();
    let day = 24 * HOUR;
    let snapshots = vec![
        listed("daily-1", "SUCCESS", NOW - 10 * day, Some("daily")),
        listed("other-1", "SUCCESS", NOW - 9 * day, Some("other")),
        listed("manual-1", "SUCCESS", NOW - 8 * day, None),
        listed("daily-2", "SUCCESS", NOW - day, Some("daily")),
        listed("daily-3", "SUCCESS", NOW - HOUR, Some("daily")),
        listed("daily-4", "IN_PROGRESS", NOW - 1000, Some("daily")),
    ];
    // Too old: daily-1 and manual-1; daily-2 and daily-3 are the newest two.
    assert_eq!(
        to_delete(&entry.policy, &deletion, snapshots.clone(), NOW),
        ["daily-1", "manual-1"]
    );

    let by_count = Deletion {
        max_age: None,
        max_count: Some(2),
        min_count: 1,
        ..deletion
    };
    assert_eq!(
        to_delete(&entry.policy, &by_count, snapshots, NOW),
        ["daily-1", "manual-1"]
    );
}

#[test]
fn deletion_runs_at_its_trigger_time() {
    let fake = Fake::default();
    let mut entry = entry(&json!({
        "deletion": {"schedule": {"cron": {"expression": "0 1 * * *"}}, "condition": {"max_count": 2}},
        "snapshot_config": {"repository": "backups"}
    }));
    fake.listed.borrow_mut().extend([
        listed("daily-1", "SUCCESS", NOW - 3000, Some("daily")),
        listed("daily-2", "SUCCESS", NOW - 2000, Some("daily")),
        listed("daily-3", "SUCCESS", NOW - 1000, Some("daily")),
    ]);
    entry.meta = step(&entry, NOW + HOUR, &fake, "a");
    assert_eq!(*fake.deleted.borrow(), ["daily-1"]);
    let workflow = entry.meta.deletion.unwrap();
    assert_eq!(workflow.current_state, "DELETION_START");
    assert_eq!(workflow.latest_execution.unwrap().status, "SUCCESS");
    assert_eq!(workflow.trigger_time, Some(NOW + 25 * HOUR));
}
