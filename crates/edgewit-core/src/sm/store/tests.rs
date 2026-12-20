use serde_json::json;

use super::*;

const NOW: i64 = 1_767_225_600_000;

fn policy(name: &str) -> Policy {
    Policy::parse(
        name,
        &json!({"creation": {"schedule": {"cron": {"expression": "0 8 * * *", "timezone": "UTC"}}},
                "snapshot_config": {"repository": "r"}}),
        NOW,
    )
    .unwrap()
}

fn store() -> (Policies, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    let policies = Policies::new(dir.path());
    policies.load().unwrap();
    (policies, dir)
}

#[test]
fn a_policy_is_created_once_and_updated_by_seq_no() {
    let (policies, dir) = store();
    let created = policies.create(policy("daily"), NOW).unwrap();
    assert_eq!((created.seq_no, created.version), (0, 1));
    assert_eq!(created.id(), "daily-sm-policy");
    assert_eq!(
        policies.create(policy("daily"), NOW).unwrap_err().reason,
        "[daily-sm-policy]: version conflict, document already exists (current version [1])"
    );
    assert_eq!(
        policies
            .update(policy("daily"), 5, 1, NOW)
            .unwrap_err()
            .reason,
        "[daily-sm-policy]: version conflict, required seqNo [5], primary term [1]. current document has seqNo [0] and \
         primary term [1]"
    );
    assert_eq!(
        policies
            .update(policy("weekly"), 0, 1, NOW)
            .unwrap_err()
            .reason,
        "[weekly-sm-policy]: version conflict, required seqNo [0], primary term [1]. but no document was found"
    );
    let updated = policies.update(policy("daily"), 0, 1, NOW).unwrap();
    assert_eq!((updated.seq_no, updated.version), (1, 2));

    let reloaded = Policies::new(dir.path());
    reloaded.load().unwrap();
    assert_eq!(reloaded.get("daily").unwrap(), updated);
}

#[test]
fn explain_shows_the_next_run_and_the_switch() {
    let (policies, _dir) = store();
    policies.create(policy("daily"), NOW).unwrap();
    assert_eq!(
        policies.get("daily").unwrap().explain(),
        json!({"name": "daily", "creation": {"current_state": "CREATION_START", "trigger": {"time": NOW + 8 * 3_600_000}},
               "policy_seq_no": 0, "policy_primary_term": 1, "enabled": true})
    );
    policies.set_enabled("daily", false, NOW + 1).unwrap();
    let stopped = policies.get("daily").unwrap();
    assert!(!stopped.policy.enabled);
    assert_eq!(stopped.policy.enabled_time, None);
    assert_eq!((stopped.seq_no, stopped.version), (1, 2));
    policies.set_enabled("daily", false, NOW + 2).unwrap();
    assert_eq!(
        policies.get("daily").unwrap().version,
        2,
        "stopping a stopped policy changes nothing"
    );
}

#[test]
fn a_missing_policy_is_not_found() {
    let (policies, _dir) = store();
    for reason in [
        policies.get("x").unwrap_err().reason,
        policies.delete("x").unwrap_err().reason,
        policies.set_enabled("x", true, NOW).unwrap_err().reason,
    ] {
        assert_eq!(reason, "Snapshot management policy not found");
    }
}
