use edgewit_core::{error::IndexError, search::validate::Checked};
use rstest::rstest;
use serde_json::{Value, json};

use super::respond;
use crate::cluster::validate::show;

fn checked(shard: u32, result: Result<String, IndexError>) -> Checked {
    Checked {
        index: "logs".to_owned(),
        uuid: "test-uuid".to_owned(),
        shard,
        result,
    }
}

#[rstest]
#[case::plain(false, false, json!({"_shards": {"total": 2, "successful": 2, "failed": 0}, "valid": false}))]
#[case::explained(true, false, json!({"_shards": {"total": 2, "successful": 2, "failed": 0}, "valid": false, "explanations": [
    {"index": "logs", "valid": true, "explanation": "t:a"},
    {"index": "logs", "valid": false, "error": "[logs/test-uuid] IllegalArgumentException[bad]"},
]}))]
#[case::every_shard(true, true, json!({"_shards": {"total": 2, "successful": 2, "failed": 0}, "valid": false, "explanations": [
    {"index": "logs", "shard": 0, "valid": true, "explanation": "t:a"},
    {"index": "logs", "shard": 1, "valid": false, "error": "[logs/test-uuid] IllegalArgumentException[bad]"},
]}))]
fn an_answer_counts_shards_and_explains_each(
    #[case] explain: bool,
    #[case] all_shards: bool,
    #[case] expected: Value,
) {
    let shards = [
        checked(0, Ok("t:a".to_owned())),
        checked(1, Err(IndexError::illegal_argument("bad"))),
    ];

    assert_eq!(respond(&show(shards.into()), explain, all_shards), expected);
}
