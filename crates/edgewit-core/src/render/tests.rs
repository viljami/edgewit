use rstest::rstest;
use serde_json::{Value, json};

use super::index;
use crate::{catalog::IndexMeta, settings::IndexSettings};

/// A group of settings is shown as it was given, and not at all without one.
#[rstest]
#[case::order("sort", json!({"field": "n", "order": ["desc"]}))]
#[case::similarity("similarity", json!({"s": {"type": "BM25", "b": "0"}}))]
fn a_group_of_settings(#[case] group: &str, #[case] given: Value) {
    let mut meta = IndexMeta::new("i").unwrap();
    let shown = |meta: &IndexMeta| index(meta)["settings"]["index"].get(group).cloned();
    assert_eq!(shown(&meta), None);
    meta.settings = IndexSettings::parse(&json!({ group: &given })).unwrap();
    assert_eq!(shown(&meta), Some(given));
}
