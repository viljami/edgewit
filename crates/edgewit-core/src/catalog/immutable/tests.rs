use rstest::{fixture, rstest};
use serde_json::json;
use tempfile::TempDir;

use crate::{
    alias::parse_actions,
    catalog::{Catalog, IndexMeta},
    error::ErrorKind,
};

/// `frozen` is immutable, `free` is not.
#[fixture]
fn kept() -> (TempDir, Catalog) {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.keep_unchanged(|name| name.starts_with("frozen"));
    for name in ["frozen", "free"] {
        catalog.create(IndexMeta::new(name).unwrap()).unwrap();
    }
    (dir, catalog)
}

#[rstest]
#[case::it("frozen", false)]
#[case::beside_another("free,frozen", false)]
#[case::another("free", true)]
fn it_is_not_deleted(kept: (TempDir, Catalog), #[case] names: &str, #[case] is_deleted: bool) {
    let names: Vec<String> = names.split(',').map(str::to_owned).collect();

    let checked = kept.1.check_mutable(&names);

    assert_eq!(checked.is_ok(), is_deleted);
    if let Err(error) = checked {
        assert_eq!(error.kind, ErrorKind::SecurityException);
        assert_eq!(error.reason, "Index is immutable");
    }
}

#[rstest]
#[case::add(json!({"add": {"index": "frozen", "alias": "a"}}), false)]
#[case::remove(json!({"remove": {"index": "frozen", "alias": "a", "must_exist": false}}), false)]
#[case::remove_index(json!({"remove_index": {"index": "frozen"}}), false)]
#[case::add_to_another(json!({"add": {"index": "free", "alias": "a"}}), true)]
#[case::remove_another(json!({"remove_index": {"index": "free"}}), true)]
fn no_action_changes_it(
    kept: (TempDir, Catalog),
    #[case] action: serde_json::Value,
    #[case] is_done: bool,
) {
    let body = json!({"actions": [action]}).to_string();
    let actions = parse_actions(body.as_bytes()).unwrap();

    let applied = kept.1.update_aliases(&actions);

    assert_eq!(applied.is_ok(), is_done, "{applied:?}");
}

#[test]
fn without_names_every_index_changes() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();

    assert!(!catalog.is_immutable("frozen"));
    assert!(catalog.check_mutable(&["frozen".to_owned()]).is_ok());
}
