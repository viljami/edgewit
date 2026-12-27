//! Which indices an `explain` lists.

use std::sync::Arc;

use rstest::rstest;
use serde_json::{Map, Value, json};

use super::{explain, metas};
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    ism::{Policy, filter::Filter, managed::Managed},
};

/// The policy that `explain` shows for each index: `one` is under `p`, `two` under `q`,
/// whose policy has started, and `free` under none.
fn listed(expr: Option<&str>, filter: &str) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    let policy = json!({"policy": {"description": "d", "default_state": "hot", "states": [{"name": "hot"}]}});
    let policy = policy.to_string();
    for id in ["p", "q"] {
        let policy = Policy::parse(id, policy.as_bytes(), 1).unwrap();
        engine.ism().put(policy, None).unwrap();
    }
    for (name, policy) in [("one", Some("p")), ("two", Some("q")), ("free", None)] {
        let meta = IndexMeta::new(name).unwrap();
        engine.catalog().create(meta.clone()).unwrap();
        if let Some(policy) = policy {
            engine.ism().add(&[meta], policy).unwrap();
        }
    }
    let two = metas(&engine, &["two".to_owned()]);
    let policy = Policy::parse("q", policy.as_bytes(), 1).unwrap();
    let start = |managed: Option<&mut Managed>| {
        managed.unwrap().policy = Some(policy.clone());
        Ok(true)
    };
    engine.ism().update(&two, start).unwrap();
    let filter = if filter.is_empty() {
        Filter::default()
    } else {
        Filter::parse(filter.as_bytes()).unwrap()
    };
    let shown = explain(&engine, expr, false, &filter).unwrap();
    let id = "index.plugins.index_state_management.policy_id";
    let policies = shown.as_object().unwrap().iter().map(|(name, entry)| {
        let entry = entry.get(id).unwrap_or(entry);
        (name.clone(), entry.clone())
    });
    policies.collect::<Map<_, _>>().into()
}

#[rstest]
#[case::every_managed(None, "", json!({"one": "p", "two": "q", "total_managed_indices": 2}))]
#[case::a_named_one_without_a_policy(Some("*"), "", json!({"one": "p", "two": "q", "free": null, "total_managed_indices": 2}))]
#[case::another_policy(None, r#"{"filter": {"policy_id": "p"}}"#, json!({"one": "p", "total_managed_indices": 1}))]
#[case::a_named_one_of_another_policy(
    Some("*"), r#"{"filter": {"policy_id": "p"}}"#,
    json!({"one": "p", "two": null, "free": null, "total_managed_indices": 1})
)]
#[case::another_state_than_that_of_a_started_policy(
    Some("*"), r#"{"filter": {"state": "cold"}}"#, json!({"one": "p", "free": null, "total_managed_indices": 1})
)]
fn an_explain_lists_what_its_filter_keeps(
    #[case] expr: Option<&str>,
    #[case] filter: &str,
    #[case] expected: Value,
) {
    assert_eq!(listed(expr, filter), expected);
}
