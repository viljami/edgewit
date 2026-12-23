use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{catalog::IndexMeta, settings::remote_store::RemoteStore};

fn settings(body: &Value) -> IndexSettings {
    IndexSettings::parse(body).unwrap()
}

fn logs(remote: bool) -> IndexMeta {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.remote_store = remote.then(|| RemoteStore {
        segments: "s".to_owned(),
        translog: "t".to_owned(),
    });
    meta
}

/// The count of an index that is `remote`-backed, once it was set to `value`.
fn update(remote: bool, value: &Value) -> Result<Option<u32>, IndexError> {
    let body = json!({ REPLICAS: value }).to_string();
    let mut meta = logs(remote);
    meta.update_settings(&Update::from_body(body.as_bytes())?)?;
    Ok(meta.settings.search_replicas)
}

/// As OpenSearch 3.10.1 refuses them.
#[rstest]
#[case::negative(json!(-1), "Failed to parse value [-1] for setting [index.number_of_search_replicas] must be >= 0")]
#[case::text(json!("x"), "Failed to parse value [x] for setting [index.number_of_search_replicas]")]
fn a_count_is_a_whole_number(#[case] value: Value, #[case] reason: &str) {
    assert_eq!(update(true, &value).unwrap_err().reason, reason);
    let created = IndexSettings::parse(&json!({ REPLICAS: value }));
    assert_eq!(created.unwrap_err().reason, reason);
}

#[test]
fn a_count_is_set_and_taken_back() {
    assert_eq!(update(true, &json!(2)), Ok(Some(2)));
    assert_eq!(update(true, &json!(null)), Ok(None));
}

/// Copies that only search read the index's repository.
#[test]
fn only_a_remote_backed_index_has_some() {
    let refused = settings(&json!({ REPLICAS: 1 })).check_search_replicas();
    assert_eq!(
        refused.unwrap_err().reason,
        "To set index.number_of_search_replicas, index.remote_store.enabled must be set to true"
    );
    assert_eq!(
        settings(&json!({ REPLICAS: 0 })).check_search_replicas(),
        Ok(())
    );
    assert!(update(false, &json!(1)).is_err());
}

#[test]
fn a_search_only_index_has_no_other_copies() {
    let mut settings = settings(&json!({ "number_of_replicas": 2, REPLICAS: 3 }));
    assert_eq!(settings.copies(), 6);
    settings.blocks.search_only(true);
    assert_eq!(settings.copies(), 3);
    settings.blocks.search_only(false);
    assert_eq!(settings.copies(), 6);
}

#[rstest]
#[case::some(json!({ REPLICAS: 1 }), true)]
#[case::none(json!({ REPLICAS: 0 }), false)]
#[case::the_default(json!({ REPLICAS: null }), false)]
#[case::others(json!({ "index.number_of_replicas": 1 }), false)]
fn an_update_that_older_nodes_do_not_know(#[case] body: Value, #[case] searches: bool) {
    let update = Update::from_body(body.to_string().as_bytes()).unwrap();
    assert_eq!(update.searches(), searches);
}
