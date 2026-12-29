use rstest::rstest;
use serde_json::{Value, json};

use super::{Defaults, IndexSettings, refuse};

const COPIES: &str =
    "expected total copies needs to be a multiple of total awareness attributes [3]";
const MOST: &str =
    "expected max cap on auto expand to be a multiple of total awareness attributes [3]";
const SEARCH: &str =
    "total search replicas needs to be a multiple of total awareness attributes [3]";

fn of(attributes: u32) -> Defaults {
    Defaults {
        attributes,
        ..Defaults::default()
    }
}

#[rstest]
#[case::one_copy(3, json!({"number_of_replicas": 0}), &[COPIES])]
#[case::two_copies(3, json!({"number_of_replicas": 1}), &[COPIES])]
#[case::three_copies(3, json!({"number_of_replicas": 2}), &[])]
#[case::six_copies(3, json!({"number_of_replicas": 5}), &[])]
#[case::up_to_two(3, json!({"auto_expand_replicas": "0-1"}), &[MOST])]
#[case::up_to_three(3, json!({"auto_expand_replicas": "0-2"}), &[])]
#[case::up_to_all(3, json!({"auto_expand_replicas": "0-all"}), &[])]
#[case::no_expanding(3, json!({"auto_expand_replicas": false, "number_of_replicas": 1}), &[COPIES])]
#[case::two_that_search(
    3,
    json!({"number_of_replicas": 2, "number_of_search_replicas": 2, "replication.type": "SEGMENT"}),
    &[SEARCH]
)]
#[case::off(1, json!({"number_of_replicas": 1}), &[])]
fn copies_are_a_multiple_of_the_attributes(
    #[case] attributes: u32,
    #[case] settings: Value,
    #[case] expected: &[&str],
) {
    let settings = IndexSettings::parse(&settings).expect("settings");
    assert_eq!(of(attributes).faults(&settings), expected);
}

#[rstest]
#[case::two_copies(&[("index.number_of_replicas", "1")], Some(COPIES))]
#[case::three_copies(&[("index.number_of_replicas", "2")], None)]
#[case::expanding_beside(&[("index.number_of_replicas", "1"), ("index.auto_expand_replicas", "0-2")], None)]
#[case::only_expanding(&[("index.auto_expand_replicas", "0-1")], None)]
#[case::another_setting(&[("index.refresh_interval", "5s")], None)]
fn a_change_is_refused_when_it_names_the_replicas(
    #[case] changes: &[(&str, &str)],
    #[case] expected: Option<&str>,
) {
    let changes = changes.iter();
    let changes: Vec<_> = changes
        .map(|(key, value)| ((*key).to_owned(), Some((*value).to_owned())))
        .collect();
    assert_eq!(of(3).fault_of_changes(&changes).as_deref(), expected);
}

#[test]
fn an_index_of_the_system_may_have_any_number() {
    let faults = [COPIES.to_owned()];
    assert!(refuse(".tasks", &faults).is_ok());
    let error = refuse("logs", &faults).expect_err("refused");
    assert_eq!(error.reason, format!("Validation Failed: 1: {COPIES};"));
}
