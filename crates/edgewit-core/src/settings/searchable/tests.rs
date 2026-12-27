use serde_json::json;

use super::*;
use crate::{
    engine::index_from,
    settings::{IndexSettings, Level},
};

const REFUSED: &str = "cannot create index with index setting \"index.store.type\"";

fn searchable() -> Searchable {
    Searchable {
        repository: "nightly".to_owned(),
        snapshot: "monday".to_owned(),
        snapshot_uuid: "u1".to_owned(),
        index: "logs".to_owned(),
    }
}

#[test]
fn the_settings_shown_are_read_back() {
    let shown: serde_json::Map<String, Value> = searchable()
        .render()
        .into_iter()
        .map(|(key, value)| (key.to_owned(), value))
        .collect();
    let settings = IndexSettings::parse(&json!({"index": shown.clone()})).unwrap();
    assert_eq!(settings.searchable, Some(searchable()));
    let body = json!({"settings": {"index": shown}}).to_string();
    let cold = index_from("cold", body.as_bytes()).unwrap();
    assert!(
        cold.with_own_store()
            .unwrap_err()
            .reason
            .starts_with(REFUSED)
    );
    assert!(index_from("logs", b"{}").unwrap().with_own_store().is_ok());
}

#[test]
fn a_part_of_the_settings_is_refused() {
    let reason = |settings: Value| IndexSettings::parse(&settings).unwrap_err().reason;
    assert!(reason(json!({"index.store.type": "remote_snapshot"})).starts_with(REFUSED));
    assert!(
        reason(json!({"index.searchable_snapshot.bogus": "x"}))
            .starts_with("unknown setting [index.searchable_snapshot.bogus]")
    );
    assert_eq!(
        reason(json!({"index.store.type": "bogus"})),
        "Unknown store type [bogus]"
    );
}

#[test]
fn an_index_searched_from_a_snapshot_takes_no_change_but_its_deletion() {
    let settings = IndexSettings {
        searchable: Some(searchable()),
        ..IndexSettings::default()
    };
    for level in [Level::Write, Level::Delete, Level::MetadataWrite] {
        assert_eq!(
            settings.allow("cold", level).unwrap_err().reason,
            "index [cold] blocked by: [FORBIDDEN/13/remote index is read-only];"
        );
    }
    for level in [Level::Read, Level::MetadataRead, Level::Placement] {
        assert!(settings.allow("cold", level).is_ok(), "{level:?}");
    }
    let states: Vec<_> = settings.block_states().map(|(id, _)| id).collect();
    assert_eq!(states, ["13"]);
}
