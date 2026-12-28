use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{FileChange, MetadataDiff};
use crate::{
    ClusterState, Command,
    state::{IndexShards, Metadata},
};

fn shards(name: &str) -> IndexShards {
    IndexShards {
        name: name.to_owned(),
        shards: 1,
        replicas: 1,
        delayed_ms: 60_000,
        ..IndexShards::default()
    }
}

fn metadata(files: &[(&str, &str)], indices: &[(&str, &str)]) -> Metadata {
    Metadata {
        files: files
            .iter()
            .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
            .collect(),
        indices: indices
            .iter()
            .map(|(uuid, name)| ((*uuid).to_owned(), shards(name)))
            .collect(),
        ..Metadata::default()
    }
}

/// The files as JSON where they parse, so that two ways of writing the same JSON compare equal.
fn contents(metadata: &Metadata) -> BTreeMap<String, Value> {
    metadata
        .files
        .iter()
        .map(|(name, text)| {
            let value = serde_json::from_str(text).unwrap_or_else(|_| Value::String(text.clone()));
            (name.clone(), value)
        })
        .collect()
}

const CATALOG: &str = r#"{
  "indices": {
    "logs": {"uuid": "u1", "settings": {"shards": 1, "tags": [null, "a"]}}
  }
}"#;

#[rstest]
#[case::shards_per_node(
    metadata(&[], &[]),
    Metadata { per_node: crate::state::limit::PerNode(3), ..metadata(&[], &[]) },
)]
#[case::nodes_drained(
    metadata(&[], &[]),
    Metadata {
        drains: crate::state::drain::Drains(vec![BTreeMap::from([("color".to_owned(), "blue".to_owned())])]),
        ..metadata(&[], &[])
    },
)]
#[case::index_added(
    metadata(&[("catalog.json", CATALOG)], &[("u1", "logs")]),
    metadata(
        &[("catalog.json", r#"{"indices": {"logs": {"uuid": "u1", "settings": {"shards": 1, "tags": [null, "a"]}},
            "metrics": {"uuid": "u2", "settings": {"shards": 2}}}}"#)],
        &[("u1", "logs"), ("u2", "metrics")],
    ),
)]
#[case::index_deleted(
    metadata(&[("catalog.json", CATALOG)], &[("u1", "logs")]),
    metadata(&[("catalog.json", r#"{"indices": {}}"#)], &[]),
)]
#[case::file_added_and_removed(
    metadata(&[("catalog.json", CATALOG)], &[]),
    metadata(&[("ism.json", "{}")], &[]),
)]
#[case::a_member_set_to_null(
    metadata(&[("catalog.json", r#"{"a": 1}"#)], &[]),
    metadata(&[("catalog.json", r#"{"a": null}"#)], &[]),
)]
#[case::not_json(
    metadata(&[("notes", "one")], &[]),
    metadata(&[("notes", "two")], &[]),
)]
fn applying_the_diff_gives_the_new_metadata(#[case] old: Metadata, #[case] new: Metadata) {
    let diff = MetadataDiff::between(&old, &new);
    let mut applied = old.clone();
    diff.apply(&mut applied);
    assert_eq!(contents(&applied), contents(&new));
    assert_eq!(applied.indices, new.indices);
    assert!(MetadataDiff::between(&applied, &new).is_empty());
}

#[test]
fn a_new_index_sends_only_its_own_catalog_entry() {
    let old = metadata(&[("catalog.json", CATALOG)], &[("u1", "logs")]);
    let new = metadata(
        &[(
            "catalog.json",
            r#"{"indices": {"logs": {"uuid": "u1", "settings": {"shards": 1, "tags": [null, "a"]}},
                "metrics": {"uuid": "u2"}}}"#,
        )],
        &[("u1", "logs"), ("u2", "metrics")],
    );
    let diff = MetadataDiff::between(&old, &new);
    assert_eq!(
        diff.files["catalog.json"],
        FileChange::Patch(json!({"indices": {"metrics": {"uuid": "u2"}}}))
    );
    assert_eq!(
        diff.indices,
        BTreeMap::from([("u2".to_owned(), Some(shards("metrics")))])
    );
}

#[rstest]
#[case::same_text(CATALOG)]
#[case::same_json_written_compactly(
    r#"{"indices":{"logs":{"uuid":"u1","settings":{"shards":1,"tags":[null,"a"]}}}}"#
)]
fn the_same_json_is_no_change(#[case] text: &str) {
    let old = metadata(&[("catalog.json", CATALOG)], &[("u1", "logs")]);
    let new = metadata(&[("catalog.json", text)], &[("u1", "logs")]);
    assert!(MetadataDiff::between(&old, &new).is_empty());
}

#[test]
fn a_null_member_sends_the_whole_file() {
    let old = metadata(&[("catalog.json", r#"{"a": 1}"#)], &[]);
    let new = metadata(&[("catalog.json", r#"{"a": 1, "b": {"c": null}}"#)], &[]);
    let diff = MetadataDiff::between(&old, &new);
    assert!(
        matches!(diff.files["catalog.json"], FileChange::Whole(_)),
        "{diff:?}"
    );
}

#[test]
fn the_state_applies_a_diff_command() {
    let old = metadata(&[("catalog.json", CATALOG)], &[("u1", "logs")]);
    let new = metadata(&[("catalog.json", r#"{"indices": {}}"#)], &[]);
    let mut state = ClusterState::default();
    state.apply(&Command::Metadata(old.clone()), 1);
    state.apply(&Command::MetadataDiff(MetadataDiff::between(&old, &new)), 2);
    assert_eq!(contents(&state.metadata), contents(&new));
    assert!(state.metadata.indices.is_empty());
    assert_eq!(state.version, 2);
}
