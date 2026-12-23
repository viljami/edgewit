use rstest::rstest;
use serde_json::{Value, json};

use super::check;

#[rstest]
#[case::every_document(json!({"total": 3}), json!({"count": 3, "_shards": {"failed": 0}}), true)]
#[case::one_was_left_out(json!({"total": 2}), json!({"count": 3, "_shards": {"failed": 0}}), false)]
#[case::one_was_read_twice(json!({"total": 4}), json!({"count": 3, "_shards": {"failed": 0}}), false)]
#[case::a_shard_did_not_answer(json!({"total": 3}), json!({"count": 3, "_shards": {"failed": 1}}), false)]
#[case::nobody_counted(json!({}), json!({}), false)]
fn a_copy_is_complete_when_the_source_has_as_many(
    #[case] done: Value,
    #[case] count: Value,
    #[case] complete: bool,
) {
    let checked = check(&done, count.as_object().unwrap());
    assert_eq!(checked.is_ok(), complete, "{checked:?}");
}
