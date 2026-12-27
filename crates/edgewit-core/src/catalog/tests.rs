//! Multi-target resolution (ADR 0005, T-51): the glob matcher and `Catalog::resolve`.

use rstest::{fixture, rstest};
use tempfile::TempDir;

use super::{Catalog, IndexMeta, glob_matches};
use crate::{error::ErrorKind, settings::Update};

#[rstest]
#[case::bare_star("*", "logs", true)]
#[case::bare_star_matches_empty("*", "", true)]
#[case::all("_all", "logs", true)]
#[case::leading_star("*-a", "logs-a", true)]
#[case::leading_star_miss("*-a", "logs-b", false)]
#[case::trailing_star("logs-*", "logs-a", true)]
#[case::trailing_star_miss("logs-*", "metrics-a", false)]
#[case::trailing_star_matches_empty("logs-*", "logs-", true)]
#[case::middle_star("lo*-a", "logs-a", true)]
#[case::middle_star_miss("lo*-a", "logs-b", false)]
#[case::several_stars("a*b*c", "axxbyyc", true)]
#[case::several_stars_adjacent("a*b*c", "abc", true)]
#[case::several_stars_wrong_order("a*b*c", "acb", false)]
#[case::prefix_and_suffix_overlap("a*a", "a", false)]
#[case::prefix_and_suffix_overlap_needs_two("a*a", "aa", true)]
#[case::longer_prefix_overlap("ab*b", "ab", false)]
#[case::middle_segment_consumed_before_suffix("*b*b", "ab", false)]
#[case::middle_segment_then_suffix("*b*b", "abb", true)]
#[case::no_star_exact("logs", "logs", true)]
#[case::no_star_longer_name("logs", "logs-a", false)]
fn glob_matches_star_runs(#[case] pattern: &str, #[case] name: &str, #[case] expected: bool) {
    assert_eq!(
        glob_matches(pattern, name),
        expected,
        "glob_matches({pattern:?}, {name:?})"
    );
}

/// The catalog lives in the returned `TempDir`, so the directory must outlive the catalog.
#[fixture]
fn catalog_with_a_b_c() -> (TempDir, Catalog) {
    let dir = tempfile::tempdir().expect("create temp data_dir");
    let catalog = Catalog::open(dir.path()).expect("open catalog");
    for name in ["c", "a", "b"] {
        catalog
            .create(IndexMeta::new(name).expect("new index meta"))
            .expect("create index");
    }
    (dir, catalog)
}

#[rstest]
#[case::all("_all", &["a", "b", "c"])]
#[case::bare_star("*", &["a", "b", "c"])]
#[case::glob_matching_nothing("zzz*", &[])]
#[case::sorted_and_deduplicated("b,a,a*", &["a", "b"])]
#[case::star_with_duplicates("c,*", &["a", "b", "c"])]
fn resolve_returns_sorted_unique_names(
    catalog_with_a_b_c: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] expected: &[&str],
) {
    let (_dir, catalog) = catalog_with_a_b_c;
    assert_eq!(catalog.resolve(expr).expect("resolve"), expected);
}

#[rstest]
fn resolve_reports_the_first_missing_concrete_name(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (_dir, catalog) = catalog_with_a_b_c;
    let err = catalog.resolve("a,x,y").expect_err("x is missing");
    assert_eq!(err.kind, ErrorKind::IndexNotFoundException);
    assert_eq!(err.index.as_deref(), Some("x"));
    assert_eq!(err.reason, "no such index [x]");
}

/// T-98: `_all` means every index only as the whole expression; in a comma list it is a concrete, invalid name.
#[rstest]
#[case::all_last("a,_all", "_all")]
#[case::all_first("_all,a", "_all")]
#[case::other_underscore_name("a,_b", "_b")]
fn resolve_rejects_underscore_part_in_list(
    catalog_with_a_b_c: (TempDir, Catalog),
    #[case] expr: &str,
    #[case] part: &str,
) {
    let (_dir, catalog) = catalog_with_a_b_c;
    let err = catalog.resolve(expr).expect_err("invalid name");
    assert_eq!(err.kind, ErrorKind::InvalidIndexNameException);
    assert_eq!(
        err.reason,
        format!("Invalid index name [{part}], must not start with '_'.")
    );
}

#[rstest]
fn delete_resolved_removes_every_match_in_one_commit(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (dir, catalog) = catalog_with_a_b_c;

    let deleted = catalog.delete_resolved("a,b*").expect("delete");

    let names: Vec<&str> = deleted.iter().map(|meta| meta.name.as_str()).collect();
    assert_eq!(names, ["a", "b"]);
    assert_eq!(catalog.resolve("*").unwrap(), ["c"]);
    let reopened = Catalog::open(dir.path()).expect("reopen");
    assert_eq!(reopened.resolve("*").unwrap(), ["c"]);
}

#[rstest]
fn delete_resolved_with_a_missing_name_deletes_nothing(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (_dir, catalog) = catalog_with_a_b_c;

    let err = catalog
        .delete_resolved("a,missing")
        .expect_err("missing name");

    assert_eq!(err.kind, ErrorKind::IndexNotFoundException);
    assert_eq!(err.index.as_deref(), Some("missing"));
    assert_eq!(catalog.resolve("*").unwrap(), ["a", "b", "c"]);
}

#[rstest]
fn delete_resolved_glob_matching_nothing_is_not_an_error(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (_dir, catalog) = catalog_with_a_b_c;

    assert!(catalog.delete_resolved("zzz*").expect("delete").is_empty());
    assert_eq!(catalog.resolve("*").unwrap(), ["a", "b", "c"]);
}

#[rstest]
fn update_resolved_changes_every_match_or_none(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (dir, catalog) = catalog_with_a_b_c;

    let changed = catalog
        .update_resolved("a,b", None, |meta| {
            meta.settings.number_of_replicas = 0;
            Ok(())
        })
        .expect("update");
    let refused = catalog.update_resolved("*", None, |meta| {
        meta.settings.number_of_replicas = 1;
        if meta.name == "c" {
            Err(crate::error::IndexError::illegal_argument("refused"))
        } else {
            Ok(())
        }
    });

    assert_eq!(changed, ["a", "b"]);
    assert_eq!(refused.expect_err("c refuses").reason, "refused");
    let reopened = Catalog::open(dir.path()).expect("reopen");
    let replicas: Vec<u32> = reopened
        .list()
        .iter()
        .map(|meta| meta.settings.number_of_replicas)
        .collect();
    assert_eq!(replicas, [0, 0, 1]);
}

#[rstest]
fn count_follows_creates_and_deletes(catalog_with_a_b_c: (TempDir, Catalog)) {
    let (_dir, catalog) = catalog_with_a_b_c;
    assert_eq!(catalog.count(), 3);

    catalog.delete_resolved("c").expect("delete");

    assert_eq!(catalog.count(), 2);
}

/// `_analyze` checks a filter against the limits that an open index has now.
#[test]
fn an_open_index_has_its_new_limits_for_analyzers() {
    let mut meta = IndexMeta::new("a").unwrap();
    let update = Update::from_body(br#"{"index.max_ngram_diff": 5}"#).unwrap();

    meta.update_settings(&update).unwrap();

    assert_eq!(meta.mappings.analyzers.differences().ngrams(), 5);
}

#[test]
fn a_catalog_that_cannot_be_read_is_not_taken_for_none() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.create(IndexMeta::new("a").unwrap()).unwrap();
    let file = dir.path().join("catalog.json");
    std::fs::remove_file(&file).unwrap();
    std::fs::create_dir(&file).unwrap();
    assert!(catalog.reload().is_err());
    assert!(catalog.contains("a"));
}
