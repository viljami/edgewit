use rstest::rstest;
use serde_json::{Value, json};

use super::Rollover;
use crate::engine::{Held, IndexStats};

const CREATED: u64 = 1_000_000;

/// An index, 90 seconds old, of 7 documents and 5 KiB, 3 KiB of them in its second shard.
fn stats() -> IndexStats {
    let held = |docs, kib: u64| Held {
        docs,
        bytes: kib * 1024,
    };
    IndexStats {
        created: CREATED,
        shards: vec![held(4, 1), held(1, 3), held(2, 1)],
    }
}

/// `body` judged by [`stats`].
fn judged(body: Value) -> (bool, Value) {
    let rollover: Rollover = serde_json::from_value(body).unwrap();
    rollover.judge(&stats(), CREATED + 90_000)
}

#[rstest]
#[case::none(json!({}), true)]
#[case::old_enough(json!({"min_index_age": "90s"}), true)]
#[case::too_young(json!({"min_index_age": "91s"}), false)]
#[case::enough_documents(json!({"min_doc_count": 7}), true)]
#[case::too_few_documents(json!({"min_doc_count": 8}), false)]
#[case::large_enough(json!({"min_size": "5kb"}), true)]
#[case::too_small(json!({"min_size": "5121b"}), false)]
#[case::a_large_shard(json!({"min_primary_shard_size": "3kb"}), true)]
#[case::small_shards(json!({"min_primary_shard_size": "4kb"}), false)]
#[case::one_of_two(json!({"min_doc_count": 8, "min_size": "5kb"}), true)]
#[case::one_of_a_group(json!({"any_of": [{"min_doc_count": 8, "min_size": "5kb"}]}), false)]
#[case::a_whole_group(json!({"any_of": [{"min_doc_count": 8}, {"min_doc_count": 7, "min_size": "5kb"}]}), true)]
fn an_index_is_due_by_its_conditions(#[case] mut body: Value, #[case] due: bool) {
    body["copy_alias"] = false.into();
    assert_eq!(judged(body).0, due);
}

#[test]
fn conditions_are_shown_beside_what_the_index_has() {
    let body = json!({
        "min_index_age": "120s", "min_doc_count": 8, "min_size": "1536b", "min_primary_shard_size": "1gb",
        "copy_alias": false,
    });
    let expected = json!({
        "min_index_age": {"condition": "2m", "current": "1.5m", "creationDate": CREATED},
        "min_doc_count": {"condition": 8, "current": 7},
        "min_size": {"condition": "1.5kb", "current": "5kb"},
        "min_primary_shard_size": {"condition": "1gb", "current": "3kb", "shard": 1},
    });
    assert_eq!(judged(body).1, expected);
}

#[test]
fn groups_are_shown_one_by_one() {
    let body = json!({"any_of": [{"min_doc_count": 8}, {"min_size": "1kb"}], "copy_alias": false});
    let expected = json!({"any_of": [
        {"min_doc_count": {"condition": 8, "current": 7}},
        {"min_size": {"condition": "1kb", "current": "5kb"}},
    ]});
    assert_eq!(judged(body).1, expected);
}

/// A node before 24.1 read neither.
#[rstest]
#[case::conditions(json!({"min_doc_count": 8}), false)]
#[case::groups(json!({"any_of": [{"min_doc_count": 8}]}), true)]
#[case::empty_indices(json!({"prevent_empty_rollover": true}), true)]
fn what_older_nodes_do_not_know(#[case] mut body: Value, #[case] is_new: bool) {
    body["copy_alias"] = false.into();
    let rollover: Rollover = serde_json::from_value(body).unwrap();
    assert_eq!(rollover.since().is_some(), is_new);
}
