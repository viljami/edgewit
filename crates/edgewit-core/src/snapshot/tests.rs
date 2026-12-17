use std::path::Path;

use serde_json::json;

use super::*;

fn repositories(data: &Path, repo: &Path) -> Repositories {
    let repositories = Repositories::new(data);
    repositories.allow(vec![repo.to_owned()]);
    repositories
}

#[test]
fn a_repository_lives_inside_path_repo() {
    let (data, repo) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let repositories = repositories(data.path(), repo.path());

    repositories
        .put(
            "backups",
            &json!({"type": "fs", "settings": {"location": "nightly", "compress": true}}),
        )
        .unwrap();
    let (repository, location) = repositories.get("backups").unwrap();
    assert_eq!(location, repo.path().join("nightly"));
    assert!(location.is_dir());
    assert_eq!(repository.settings["compress"], "true");

    let outside = repositories.put(
        "out",
        &json!({"type": "fs", "settings": {"location": "../elsewhere"}}),
    );
    assert_eq!(outside.unwrap_err().kind, ErrorKind::RepositoryException);
    let other_type = repositories.put("s3", &json!({"type": "s3", "settings": {"bucket": "b"}}));
    assert_eq!(
        other_type.unwrap_err().reason,
        "[s3] repository type [s3] does not exist"
    );

    repositories.delete("back*").unwrap();
    assert_eq!(
        repositories.get("backups").unwrap_err().kind,
        ErrorKind::RepositoryMissingException
    );
    assert_eq!(
        repositories.delete("backups").unwrap_err().reason,
        "[backups] missing"
    );
}

#[test]
fn without_path_repo_no_repository_can_be_registered() {
    let data = tempfile::tempdir().unwrap();
    let error = Repositories::new(data.path())
        .put(
            "r",
            &json!({"type": "fs", "settings": {"location": "/tmp/r"}}),
        )
        .unwrap_err();
    assert_eq!(
        error.reason,
        "[r] location [/tmp/r] doesn't match any of the locations specified by path.repo because this setting is empty"
    );
}

#[test]
fn a_snapshot_keeps_its_shards_and_description() {
    let location = tempfile::tempdir().unwrap();
    let records = vec![crate::wal::Record {
        seq_no: 0,
        op: crate::wal::Op::Index,
        id: "1".into(),
        version: 1,
        source: Some(r#"{"a":1}"#.into()),
    }];
    layout::write_shard(location.path(), "s1", "logs", 0, &records).unwrap();
    let info = layout::Info {
        snapshot: "s1".into(),
        uuid: "u".into(),
        indices: [(
            "logs".to_owned(),
            layout::Index {
                body: json!({}),
                shards: 1,
            },
        )]
        .into(),
        include_global_state: true,
        start_time_in_millis: 1,
        end_time_in_millis: 2,
        shards_total: 1,
        shards_failed: 0,
    };
    layout::write_info(location.path(), &info).unwrap();

    assert_eq!(
        layout::read_shard(location.path(), "s1", "logs", 0).unwrap(),
        records
    );
    assert!(!layout::has_shard(location.path(), "s1", "logs", 1));
    assert_eq!(layout::list(location.path(), "r").unwrap(), [info]);
    layout::delete(location.path(), "r", "s1").unwrap();
    assert_eq!(
        layout::read_info(location.path(), "r", "s1")
            .unwrap_err()
            .reason,
        "[r:s1] is missing"
    );
}
