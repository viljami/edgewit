use rstest::rstest;
use serde_json::{Value, json};

use super::take;

#[rstest]
#[case::stored(json!({"blocks": {"write": "true"}}), Some(json!({"blocks": {"write": "true"}})))]
#[case::given_in_the_request(json!({"blocks.read": true}), Some(json!({"blocks.read": true})))]
#[case::none(json!({}), None)]
fn the_blocks_leave_the_create_body(#[case] blocks: Value, #[case] taken: Option<Value>) {
    let kept = json!({"settings": {"index": {"number_of_shards": "2"}}, "mappings": {}});
    let mut body = kept.clone();
    let settings = body["settings"]["index"].as_object_mut().unwrap();
    settings.extend(blocks.as_object().unwrap().clone());
    assert_eq!(take(&mut body), taken);
    assert_eq!(body, kept);
}
