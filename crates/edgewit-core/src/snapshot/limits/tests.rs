use std::{path::Path, time::Duration};

use rstest::rstest;
use serde_json::{Value, json};

use super::{DEFAULT_RATE, Limits, Repositories, Repository};
use crate::{
    snapshot::{blobs, blobs::DIR},
    wal::{Op, Record},
};

fn read(settings: Value) -> Result<Limits, crate::error::IndexError> {
    let Value::Object(settings) = settings else {
        panic!("settings are an object");
    };
    let kind = "fs".to_owned();
    Limits::of("r", &Repository { kind, settings })
}

fn repositories(data: &Path, repo: &Path) -> Repositories {
    let repositories = Repositories::new(data);
    repositories.allow(vec![repo.to_owned()]);
    repositories
}

fn record(n: u64, text: &str) -> Record {
    Record {
        seq_no: n,
        op: Op::Index,
        id: n.to_string(),
        version: 1,
        source: Some(format!("{{\"n\":\"{text}\"}}")),
        routing: None,
    }
}

#[test]
fn settings_say_what_a_repository_allows() {
    let default = Limits {
        read_only: false,
        snapshot_rate: DEFAULT_RATE,
        restore_rate: 0,
        chunk: usize::MAX,
    };
    assert_eq!(read(json!({"location": "x", "any": "x"})).unwrap(), default);
    let all = json!({
        "readonly": "true", "max_snapshot_bytes_per_sec": "0", "max_restore_bytes_per_sec": "1kb",
        "chunk_size": "5b", "compress": "true",
    });
    let expected = Limits {
        read_only: true,
        snapshot_rate: 0,
        restore_rate: 1024,
        chunk: 5,
    };
    assert_eq!(read(all).unwrap(), expected);
    let unlimited = read(json!({"max_snapshot_bytes_per_sec": "-1"})).unwrap();
    assert_eq!(unlimited.snapshot_rate, 0);
}

#[rstest]
#[case::readonly(
    "readonly",
    "x",
    "Failed to parse value [x] as only [true] or [false] are allowed."
)]
#[case::compress(
    "compress",
    "1",
    "Failed to parse value [1] as only [true] or [false] are allowed."
)]
#[case::rate(
    "max_restore_bytes_per_sec",
    "5",
    "failed to parse setting [max_restore_bytes_per_sec] with value [5] as a size in bytes: unit is missing or \
     unrecognized"
)]
#[case::chunk(
    "chunk_size",
    "4b",
    "failed to parse value [4b] for setting [chunk_size], must be >= [5b]"
)]
fn a_value_that_a_setting_does_not_take_is_refused(
    #[case] name: &str,
    #[case] value: &str,
    #[case] why: &str,
) {
    let error = read(json!({name: value})).unwrap_err();
    assert_eq!(error.reason, "[r] failed to create repository");
    let cause = error.detail.unwrap().caused_by.unwrap();
    assert_eq!(cause.reason, why);
}

#[test]
fn a_repository_is_no_system_one_by_its_settings() {
    let error = read(json!({"system_repository": "true"})).unwrap_err();
    assert_eq!(
        error.reason,
        "[r] setting system_repository cannot provide system repository setting; this setting is managed by \
         OpenSearch"
    );
    let error = read(json!({"system_repository": "x"})).unwrap_err();
    assert_eq!(
        error.reason,
        "Failed to parse value [x] as only [true] or [false] are allowed."
    );
}

#[test]
fn nothing_is_written_into_a_read_only_repository() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repositories = repositories(data.path(), repo.path());
    let body = json!({"type": "fs", "settings": {"location": "a", "readonly": true}});
    let error = repositories.put("r", &body).unwrap_err();
    assert_eq!(
        error.reason,
        "[r] path  is not accessible on cluster-manager node"
    );
    repositories.register("r", &body, false).unwrap();
    assert!(!repo.path().join("a").exists());
    std::fs::create_dir(repo.path().join("a")).unwrap();
    repositories.put("r", &body).unwrap();
    assert!(repositories.is_read_only("r").unwrap());
    let error = repositories.for_snapshots("r").unwrap_err();
    assert_eq!(
        error.reason,
        "[r] cannot create snapshot in a readonly repository"
    );
    let error = repositories
        .check_writable("r", "run cleanup on")
        .unwrap_err();
    assert_eq!(
        error.reason,
        "[r] cannot run cleanup on readonly repository"
    );
    repositories.for_restores("r").unwrap();
}

#[test]
fn each_repository_has_a_pace_for_snapshots_and_one_for_restores() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repositories = repositories(data.path(), repo.path());
    let body = json!({"type": "fs", "settings": {
        "location": "a", "max_snapshot_bytes_per_sec": "1kb", "max_restore_bytes_per_sec": "2kb",
    }});
    repositories.put("a", &body).unwrap();
    repositories.put("b", &body).unwrap();
    let took = |work: &dyn Fn()| {
        let started = std::time::Instant::now();
        work();
        started.elapsed()
    };
    let write = |name: &str| {
        let store = repositories.for_snapshots(name).unwrap();
        store.write("f", &[0; 256]).unwrap();
    };
    let quarter = Duration::from_millis(250);
    assert!(took(&|| write("a")) < quarter);
    assert!(took(&|| write("b")) < quarter, "another repository");
    assert!(took(&|| write("a")) >= Duration::from_millis(150));
    let read = || {
        let store = repositories.for_restores("a").unwrap();
        assert_eq!(store.read("f").unwrap().unwrap().len(), 256);
    };
    assert!(took(&read) < Duration::from_millis(125));
    assert!(took(&read) >= Duration::from_millis(75));
}

#[test]
fn chunks_are_as_small_as_asked() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repositories = repositories(data.path(), repo.path());
    let records: Vec<Record> = (0..100).map(|n| record(n, "text")).collect();
    for (name, chunk, least, most) in [("a", "1kb", 5, 20), ("b", "5b", 100, 100)] {
        let body = json!({"type": "fs", "settings": {"location": name, "chunk_size": chunk}});
        repositories.put(name, &body).unwrap();
        let store = repositories.for_snapshots(name).unwrap();
        let list = blobs::write(&store, records.iter().cloned().map(Ok)).unwrap();
        assert!((least..=most).contains(&list.blobs().len()), "{name}");
        assert_eq!(blobs::read(&store, list.blobs()).unwrap(), records);
        for file in std::fs::read_dir(repo.path().join(name).join(DIR)).unwrap() {
            let size = file.unwrap().metadata().unwrap().len();
            assert!(size <= 1024, "{name} has a chunk of {size} bytes");
        }
    }
}

#[test]
fn documents_that_fit_are_in_one_chunk() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repositories = repositories(data.path(), repo.path());
    let chunks = |settings: Value, records: &[Record]| {
        let body = json!({"type": "fs", "settings": settings});
        repositories.put("r", &body).unwrap();
        let store = repositories.for_snapshots("r").unwrap();
        blobs::write(&store, records.iter().cloned().map(Ok))
            .unwrap()
            .blobs()
            .len()
    };
    let small: Vec<Record> = (0..8).map(|n| record(n, "x")).collect();
    let line = serde_json::to_vec(&small[0]).unwrap().len() + 1;
    let two = json!({"location": "a", "chunk_size": format!("{}b", 2 * line)});
    assert_eq!(chunks(two, &small), 4);
    // Without a smaller size a chunk ends after the document that brings it to 8 MB, as in older snapshots.
    let text = "x".repeat(3 << 20);
    let large: Vec<Record> = (0..3).map(|n| record(n, &text)).collect();
    let free = "max_snapshot_bytes_per_sec";
    assert_eq!(chunks(json!({"location": "a", free: "0"}), &large), 1);
    let same = json!({"location": "b", free: "0", "chunk_size": "8mb"});
    assert_eq!(chunks(same, &large), 1);
}
