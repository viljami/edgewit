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
    let nightly = repo.path().join("nightly");
    assert_eq!(location.location(), nightly.display().to_string());
    assert!(nightly.is_dir());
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
        routing: None,
    }];
    layout::write_shard(
        &crate::snapshot::store::FsStore::new(location.path()),
        "s1",
        "logs",
        0,
        records.iter().cloned().map(Ok),
    )
    .unwrap();
    let info = layout::Info {
        snapshot: "s1".into(),
        uuid: "u".into(),
        indices: [(
            "logs".to_owned(),
            layout::Index {
                body: json!({}),
                shards: 1,
                data_stream: None,
            },
        )]
        .into(),
        include_global_state: true,
        metadata: None,
        start_time_in_millis: 1,
        end_time_in_millis: 2,
        shards_total: 1,
        shards_failed: 0,
        in_progress: false,
        taker: None,
    };
    layout::write_info(
        &crate::snapshot::store::FsStore::new(location.path()),
        &info,
    )
    .unwrap();

    assert_eq!(
        layout::read_shard(
            &crate::snapshot::store::FsStore::new(location.path()),
            "s1",
            "logs",
            0
        )
        .unwrap(),
        records
    );
    assert!(!layout::has_shard(
        &crate::snapshot::store::FsStore::new(location.path()),
        "s1",
        "logs",
        1
    ));
    assert_eq!(
        layout::list(&crate::snapshot::store::FsStore::new(location.path()), "r").unwrap(),
        std::slice::from_ref(&info)
    );
    layout::delete(
        &crate::snapshot::store::FsStore::new(location.path()),
        "r",
        "s1",
    )
    .unwrap();
    assert_eq!(
        layout::read_info(
            &crate::snapshot::store::FsStore::new(location.path()),
            "r",
            "s1"
        )
        .unwrap_err()
        .reason,
        "[r:s1] is missing"
    );
    // Shards written after a running snapshot was deleted are discarded; a described snapshot stays.
    layout::write_shard(
        &crate::snapshot::store::FsStore::new(location.path()),
        "s1",
        "logs",
        0,
        records.iter().cloned().map(Ok),
    )
    .unwrap();
    layout::discard(&crate::snapshot::store::FsStore::new(location.path()), "s1").unwrap();
    assert!(!location.path().join("s1").exists());
    layout::write_info(
        &crate::snapshot::store::FsStore::new(location.path()),
        &info,
    )
    .unwrap();
    layout::discard(&crate::snapshot::store::FsStore::new(location.path()), "s1").unwrap();
    assert!(layout::exists(
        &crate::snapshot::store::FsStore::new(location.path()),
        "s1"
    ));
}

#[test]
fn a_name_that_leaves_the_repository_reaches_nothing() {
    let root = tempfile::tempdir().unwrap();
    let (location, sibling) = (
        crate::snapshot::store::FsStore::new(&root.path().join("repo")),
        crate::snapshot::store::FsStore::new(&root.path().join("other")),
    );
    let info = layout::Info {
        snapshot: "s1".into(),
        uuid: "u".into(),
        indices: BTreeMap::new(),
        include_global_state: true,
        metadata: None,
        start_time_in_millis: 1,
        end_time_in_millis: 2,
        shards_total: 0,
        shards_failed: 0,
        in_progress: false,
        taker: None,
    };
    layout::write_info(&sibling, &info).unwrap();
    std::fs::create_dir_all(root.path().join("repo")).unwrap();

    for name in ["../other/s1", "..", ".", "a/b", "a\\b", ""] {
        assert!(!layout::exists(&location, name), "{name}");
        let refused = layout::delete(&location, "r", name).unwrap_err();
        assert_eq!(
            refused.kind,
            crate::error::ErrorKind::SnapshotMissingException,
            "{name}"
        );
        let refused = layout::read_info(&location, "r", name).unwrap_err();
        assert_eq!(
            refused.kind,
            crate::error::ErrorKind::SnapshotMissingException,
            "{name}"
        );
        assert!(
            layout::read_shard(&location, name, "logs", 0).is_err(),
            "{name}"
        );
        assert!(
            layout::write_shard(&location, "s2", name, 0, []).is_err(),
            "{name}"
        );
    }
    assert!(layout::exists(&sibling, "s1"));
}

#[test]
fn a_symbolic_link_inside_path_repo_cannot_lead_out_of_it() {
    let (data, repo, outside) = (
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
        tempfile::tempdir().unwrap(),
    );
    std::os::unix::fs::symlink(outside.path(), repo.path().join("escape")).unwrap();
    std::os::unix::fs::symlink(repo.path().join("nightly"), repo.path().join("inside")).unwrap();
    let repositories = repositories(data.path(), repo.path());

    for location in ["escape", "escape/deeper"] {
        let refused = repositories.put(
            "out",
            &json!({"type": "fs", "settings": {"location": location}}),
        );
        assert_eq!(
            refused.unwrap_err().reason,
            format!(
                "[out] location [{location}] doesn't match any of the locations specified by path.repo"
            )
        );
    }
    std::fs::create_dir(repo.path().join("nightly")).unwrap();
    repositories
        .put(
            "in",
            &json!({"type": "fs", "settings": {"location": "inside"}}),
        )
        .unwrap();
}

#[test]
fn a_snapshot_keeps_its_global_state_files_by_plain_name() {
    let location = tempfile::tempdir().unwrap();
    layout::write_global(
        &crate::snapshot::store::FsStore::new(location.path()),
        "s1",
        "templates.json",
        b"{}",
    )
    .unwrap();
    assert_eq!(
        layout::read_global(
            &crate::snapshot::store::FsStore::new(location.path()),
            "s1",
            "templates.json"
        )
        .unwrap(),
        Some(b"{}".to_vec())
    );
    assert_eq!(
        layout::read_global(
            &crate::snapshot::store::FsStore::new(location.path()),
            "s1",
            "other.json"
        )
        .unwrap(),
        None
    );
    for name in ["../escape.json", "a/b.json", ".."] {
        assert!(
            layout::write_global(
                &crate::snapshot::store::FsStore::new(location.path()),
                "s1",
                name,
                b"{}"
            )
            .is_err(),
            "{name}"
        );
    }
    assert!(
        layout::write_global(
            &crate::snapshot::store::FsStore::new(location.path()),
            "..",
            "templates.json",
            b"{}"
        )
        .is_err()
    );
}

/// An `fs` store in which a running snapshot's writer adds a file while the snapshot is removed, as it can between
/// `remove_dir_all` listing a directory and removing it.
#[derive(Debug)]
struct WriterStillWriting(crate::snapshot::store::FsStore);

impl crate::snapshot::store::Store for WriterStillWriting {
    fn location(&self) -> String {
        self.0.location()
    }

    fn read(&self, key: &str) -> std::io::Result<Option<Vec<u8>>> {
        self.0.read(key)
    }

    fn write(&self, key: &str, bytes: &[u8]) -> std::io::Result<()> {
        self.0.write(key, bytes)
    }

    fn touch(&self, key: &str) -> std::io::Result<bool> {
        self.0.touch(key)
    }

    fn size(&self, key: &str) -> std::io::Result<Option<u64>> {
        self.0.size(key)
    }

    fn remove(&self, key: &str) -> std::io::Result<()> {
        self.0.remove(key)
    }

    fn list(&self, prefix: &str) -> std::io::Result<Vec<crate::snapshot::store::Object>> {
        self.0.list(prefix)
    }

    fn children(&self, prefix: &str) -> std::io::Result<Vec<String>> {
        self.0.children(prefix)
    }

    fn remove_all(&self, prefix: &str) -> std::io::Result<()> {
        self.0
            .write(&format!("{prefix}/indices/logs/1.json"), b"[]")?;
        Err(std::io::ErrorKind::DirectoryNotEmpty.into())
    }
}

#[test]
fn deleting_a_snapshot_being_written_leaves_the_rest_to_its_writer() {
    let location = tempfile::tempdir().unwrap();
    let store = WriterStillWriting(crate::snapshot::store::FsStore::new(location.path()));
    let info = layout::Info {
        snapshot: "s1".into(),
        uuid: "u".into(),
        indices: std::collections::BTreeMap::new(),
        include_global_state: false,
        metadata: None,
        start_time_in_millis: 1,
        end_time_in_millis: 1,
        shards_total: 0,
        shards_failed: 0,
        in_progress: true,
        taker: None,
    };
    layout::write_info(&store, &info).unwrap();

    layout::delete(&store, "r", "s1").unwrap();

    assert!(!layout::exists(&store, "s1"));
    assert_eq!(
        layout::delete(&store, "r", "s1").unwrap_err().reason,
        "[r:s1] is missing"
    );
    // The writer finds its snapshot gone and discards what it wrote.
    layout::discard(&store.0, "s1").unwrap();
    assert!(!location.path().join("s1").exists());
}
