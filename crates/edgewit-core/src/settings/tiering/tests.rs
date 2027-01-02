use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{catalog::IndexMeta, render, settings::Update, snapshot};

const PRIVATE: &str =
    "Validation Failed: 1: private index setting [index.tiering.state] can not be set explicitly;";

fn logs(replicas: u32, expands: Option<&str>) -> IndexMeta {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.settings.number_of_replicas = replicas;
    meta.settings.auto_expand_replicas = expands.map(str::to_owned);
    meta
}

/// What `GET /logs` shows of the tier: the state, `index.warm` and the kind of store.
fn shown(meta: &IndexMeta) -> [Value; 3] {
    let index = &render::index(meta)["settings"]["index"];
    let store = &index["composite_store"]["type"];
    [&index["tiering"]["state"], &index["warm"], store].map(Value::clone)
}

#[test]
fn an_index_goes_to_the_warm_nodes_and_back() {
    let mut meta = logs(1, None);
    assert_eq!(shown(&meta), [Value::Null, Value::Null, Value::Null]);
    assert_eq!(meta.settings.tier(), State::Hot);
    for (to_warm, steps) in [
        (
            true,
            [
                ["HOT_TO_WARM", "true", "tiered-storage"],
                ["WARM", "true", "tiered-storage"],
            ],
        ),
        (
            false,
            [
                ["WARM_TO_HOT", "false", "default"],
                ["HOT", "false", "default"],
            ],
        ),
    ] {
        meta.settings.start_moving(to_warm, 7);
        assert!(meta.settings.tier().is_moving());
        assert_eq!(shown(&meta), steps[0].map(Value::from));
        meta.settings.arrive();
        assert!(!meta.settings.tier().is_moving());
        assert_eq!(shown(&meta), steps[1].map(Value::from));
    }
    assert_eq!(meta.settings.tiering.unwrap().started_ms, 7);
}

#[rstest]
#[case(true, State::Hot)]
#[case(false, State::Warm)]
fn a_cancelled_move_leaves_the_index_where_it_was(#[case] to_warm: bool, #[case] was: State) {
    let mut meta = logs(1, None);
    meta.settings.start_moving(to_warm, 7);
    meta.settings.stop_moving();
    assert_eq!(meta.settings.tier(), was);
}

#[rstest]
#[case::none(0, None, 1)]
#[case::two(2, None, 1)]
#[case::as_many_as_nodes(2, Some("0-all"), 2)]
fn an_index_that_moves_has_one_replica(
    #[case] replicas: u32,
    #[case] expands: Option<&str>,
    #[case] then: u32,
) {
    let mut meta = logs(replicas, expands);
    meta.settings.start_moving(true, 7);
    assert_eq!(meta.settings.number_of_replicas, then);
}

#[test]
fn no_client_sets_the_state() {
    let given = json!({"index": {"tiering": {"state": "WARM"}}});
    assert_eq!(IndexSettings::parse(&given).unwrap_err().reason, PRIVATE);
    let refused = Update::from_body(given.to_string().as_bytes()).unwrap_err();
    assert_eq!(
        refused.reason,
        "can not update private setting [index.tiering.state]; this setting is managed by OpenSearch"
    );
}

#[test]
fn a_copy_of_the_index_starts_on_the_hot_nodes() {
    let mut meta = logs(1, None);
    meta.settings.start_moving(true, 7);
    let body = snapshot::create_body(&meta);
    let copy = IndexSettings::parse(&body["settings"]).unwrap();
    assert_eq!(copy.tiering, None);
}
