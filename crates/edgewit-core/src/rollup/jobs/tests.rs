use super::{Entry, Jobs, Status};
use crate::{error::ErrorKind, rollup::Job};

const NOW: i64 = 1_797_413_000_000;

fn job(id: &str, start: i64) -> Job {
    let body = serde_json::json!({"rollup": {
        "source_index": "src", "target_index": "dst", "description": "",
        "schedule": {"interval": {"period": 1, "unit": "Minutes", "start_time": start}}, "page_size": 10,
        "dimensions": [{"date_histogram": {"source_field": "t", "fixed_interval": "1h"}}]
    }});
    Job::parse(id, body.to_string().as_bytes(), NOW).unwrap()
}

fn loaded(dir: &std::path::Path) -> Jobs {
    let jobs = Jobs::new(dir);
    jobs.load().unwrap();
    jobs
}

#[test]
fn the_api_waits_for_load() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = Jobs::new(dir.path());
    assert_eq!(
        jobs.list().unwrap_err().kind,
        ErrorKind::ClusterBlockException
    );
}

#[test]
fn jobs_are_created_once_and_survive_a_reload() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let created = jobs.create(job("a", NOW), NOW).unwrap();
    assert_eq!((created.seq_no, created.version), (0, 1));
    let conflict = jobs.create(job("a", NOW), NOW).unwrap_err();
    assert_eq!(conflict.kind, ErrorKind::VersionConflictEngineException);
    assert_eq!(
        conflict.reason,
        "[a]: version conflict, document already exists (current version [1])"
    );
    jobs.create(job("b", NOW), NOW).unwrap();

    let reloaded = loaded(dir.path());
    let ids: Vec<String> = reloaded
        .list()
        .unwrap()
        .into_iter()
        .map(|entry| entry.job.id)
        .collect();
    assert_eq!(ids, ["a", "b"]);
    assert_eq!(reloaded.get("a").unwrap(), created);
}

#[test]
fn missing_jobs_are_404_status_exceptions() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let get = jobs.get("x").unwrap_err();
    assert_eq!(
        (get.kind, get.reason.as_str()),
        (ErrorKind::StatusException, "Rollup not found")
    );
    let delete = jobs.delete("x").unwrap_err();
    assert_eq!(delete.reason, "Rollup x is not found");
    assert_eq!(
        jobs.set_enabled("x", true, NOW).unwrap_err().reason,
        "Rollup not found"
    );
    jobs.create(job("x", NOW), NOW).unwrap();
    jobs.delete("x").unwrap();
    assert_eq!(jobs.get("x").unwrap_err().kind, ErrorKind::StatusException);
}

#[test]
fn a_job_is_due_one_period_after_its_start_and_after_each_run() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    jobs.create(job("a", NOW), NOW).unwrap();
    assert!(jobs.due(NOW + 59_999).unwrap().is_empty());
    assert_eq!(jobs.due(NOW + 60_000).unwrap().len(), 1);
    jobs.finish_run("a", NOW + 60_500, |_| {}).unwrap();
    assert!(jobs.due(NOW + 119_999).unwrap().is_empty());
    assert_eq!(jobs.due(NOW + 120_000).unwrap().len(), 1);
}

#[test]
fn a_start_time_long_past_counts_whole_periods_from_it() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    jobs.create(job("a", 1_000), NOW).unwrap();
    let next = jobs.get("a").unwrap().meta.next_run;
    assert!(
        next > NOW && next <= NOW + 60_000 && (next - 1_000) % 60_000 == 0,
        "{next}"
    );
}

#[test]
fn stop_disables_and_start_enables_again() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    jobs.create(job("a", NOW), NOW).unwrap();
    jobs.finish_run("a", NOW, |entry| {
        entry.meta.metadata_id = Some("m".to_owned());
        entry.meta.status = Some(Status::Started);
    })
    .unwrap();
    jobs.set_enabled("a", false, NOW + 1).unwrap();
    let stopped = jobs.get("a").unwrap();
    assert!(!stopped.job.enabled);
    assert_eq!(stopped.job.enabled_time, None);
    assert_eq!(stopped.meta.status, Some(Status::Stopped));
    assert!(jobs.due(NOW + 3_600_000).unwrap().is_empty());

    jobs.set_enabled("a", true, NOW + 2).unwrap();
    let started = jobs.get("a").unwrap();
    assert_eq!(started.job.enabled_time, Some(NOW + 2));
    assert_eq!(started.meta.status, Some(Status::Started));
}

#[test]
fn explain_is_null_before_the_first_run() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let entry = jobs.create(job("a", NOW), NOW).unwrap();
    assert_eq!(
        entry.explain(),
        serde_json::json!({"metadata_id": null, "rollup_metadata": null})
    );
}

#[test]
fn a_job_is_replaced_by_a_new_version_of_it() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let missing = jobs.replace(job("a", NOW), (0, 1), NOW).unwrap_err();
    assert_eq!(
        (missing.kind, missing.reason.as_str()),
        (ErrorKind::StatusException, "Rollup not found")
    );
    jobs.create(job("a", NOW), NOW).unwrap();
    jobs.finish_run("a", NOW, |entry| {
        entry.meta.metadata_id = Some("m".to_owned());
        entry.meta.status = Some(Status::Finished);
    })
    .unwrap();
    let old = jobs.get("a").unwrap();
    let seq_no = i64::try_from(old.seq_no).unwrap();

    let mut other = job("a", NOW);
    (other.continuous, other.target_index) = (true, "else".to_owned());
    let refused = jobs.replace(other, (seq_no, 1), NOW).unwrap_err();
    assert_eq!(
        (refused.kind, refused.reason.as_str()),
        (
            ErrorKind::RefusedStatusException,
            "Not allowed to modify [continuous, target_index]"
        )
    );
    for (version, given) in [
        ((seq_no + 1, 1), "required seqNo [2], primary term [1]"),
        ((seq_no, 2), "required seqNo [1], primary term [2]"),
        ((-1, 1), "required seqNo [-1], primary term [1]"),
    ] {
        let refused = jobs.replace(job("a", NOW), version, NOW).unwrap_err();
        assert_eq!(refused.kind, ErrorKind::VersionConflictEngineException);
        let why = format!(
            "[a]: version conflict, {given}. current document has seqNo [1] and primary term [1]"
        );
        assert_eq!(refused.reason, why);
    }
    assert_eq!(jobs.get("a").unwrap(), old, "none of them changed it");

    let mut new = job("a", NOW + 5);
    (new.page_size, new.metadata_id) = (20, Some("m".to_owned()));
    let kept = jobs.replace(new.clone(), (seq_no, 1), NOW).unwrap();
    assert_eq!((kept.version, kept.seq_no), (3, 2));
    assert_eq!(
        kept.meta.status,
        Some(Status::Finished),
        "it names its state"
    );
    assert_eq!(kept.meta.next_run, NOW + 5);
    assert_eq!(jobs.get("a").unwrap(), kept);
    let mut other = new.clone();
    other.metadata_id = Some("n".to_owned());
    for (seq_no, new) in [
        (2, other),
        (
            3,
            Job {
                metadata_id: None,
                ..new
            },
        ),
    ] {
        let fresh = jobs.replace(new, (seq_no, 1), NOW).unwrap();
        assert_eq!((fresh.meta.status, fresh.meta.metadata_id), (None, None));
    }
}

#[test]
fn the_end_of_a_window_without_an_interval_is_unknown() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let mut entry = jobs.create(job("a", NOW), NOW).unwrap();
    entry.job.continuous = true;
    entry.meta.metadata_id = Some("m".to_owned());
    entry.meta.next_window_start = Some(0);
    let window = |entry: &Entry| entry.explain()["rollup_metadata"]["continuous"].clone();
    assert_eq!(
        window(&entry),
        serde_json::json!({"next_window_start_time": 0, "next_window_end_time": 3_600_000})
    );
    entry.job.dimensions.clear();
    assert_eq!(
        window(&entry),
        serde_json::json!({"next_window_start_time": 0, "next_window_end_time": null})
    );
}

/// OpenSearch 3.10.1 rewrites the job document on every `_stop`, on a `_start` of a stopped job, on the first run and
/// when a run disables the job; a delete is one more write.
#[test]
fn each_write_of_the_job_document_is_a_new_version() {
    let dir = tempfile::tempdir().unwrap();
    let jobs = loaded(dir.path());
    let version = |id: &str| jobs.get(id).unwrap().version;
    jobs.create(job("a", NOW), NOW).unwrap();
    assert_eq!(jobs.delete("a").unwrap().version, 2);

    jobs.create(job("b", NOW), NOW).unwrap();
    let mut seen = vec![version("b")];
    for enabled in [false, false, true, true] {
        jobs.set_enabled("b", enabled, NOW).unwrap();
        seen.push(version("b"));
    }
    assert_eq!(seen, [1, 2, 3, 4, 4]);
    let run = |entry: &mut Entry| entry.meta.metadata_id = Some("m".to_owned());
    jobs.finish_run("b", NOW, run).unwrap();
    jobs.finish_run("b", NOW, run).unwrap();
    assert_eq!(version("b"), 5);
    jobs.finish_run("b", NOW, |entry| entry.job.enabled = false)
        .unwrap();
    assert_eq!(version("b"), 6);
    let deleted = jobs.delete("b").unwrap();
    assert_eq!(deleted.version, 7);
    assert_eq!(deleted.seq_no, 8);
}
