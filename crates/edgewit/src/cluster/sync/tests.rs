use rstest::rstest;

use super::{is_stale, same};

#[rstest]
#[case::older(4, 5, true)]
#[case::the_same(5, 5, false)]
#[case::newer(6, 5, false)]
fn only_a_state_older_than_the_applied_one_is_stale(
    #[case] version: u64,
    #[case] synced: u64,
    #[case] stale: bool,
) {
    assert_eq!(is_stale(version, synced), stale);
}

#[rstest]
#[case::equal_text("{\"a\": 1}", "{\"a\": 1}", true)]
#[case::the_same_json_written_another_way("{\n  \"a\": 1\n}", "{\"a\":1}", true)]
#[case::other_json("{\"a\": 1}", "{\"a\": 2}", false)]
#[case::not_json("one", "two", false)]
fn a_metadata_file_is_unchanged_when_it_says_the_same(
    #[case] one: &str,
    #[case] other: &str,
    #[case] expected: bool,
) {
    assert_eq!(same(one, other), expected);
}

#[test]
fn a_published_security_file_is_written_privately_and_named() {
    use std::os::unix::fs::PermissionsExt;

    let data_dir = tempfile::tempdir().expect("data dir");
    let mut metadata = edgewit_cluster::Metadata::default();
    metadata
        .files
        .insert("_security/api_tokens.json".to_owned(), "[]".to_owned());
    metadata
        .files
        .insert("cluster_settings.json".to_owned(), "{}".to_owned());
    metadata
        .files
        .insert("../elsewhere.json".to_owned(), "{}".to_owned());

    let changed = super::write_files(data_dir.path(), &metadata).expect("write");
    let again = super::write_files(data_dir.path(), &metadata).expect("write again");

    assert_eq!(
        changed,
        ["_security/api_tokens.json", "cluster_settings.json"]
    );
    assert!(again.is_empty());
    let dir = data_dir.path().join("_security");
    assert_eq!(
        std::fs::metadata(&dir).expect("dir").permissions().mode() & 0o777,
        0o700
    );
    assert_eq!(
        std::fs::read_to_string(dir.join("api_tokens.json")).expect("file"),
        "[]"
    );
    assert!(!data_dir.path().join("../elsewhere.json").exists());
}
