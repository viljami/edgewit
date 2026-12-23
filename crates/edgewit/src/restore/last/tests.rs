use edgewit_core::settings::IndexSettings;
use rstest::rstest;
use serde_json::{Value, json};

use super::{any, opened, take};

#[rstest]
#[case::stored(
    json!({"index": {"blocks": {"write": "true"}, "default_pipeline": "p", "number_of_shards": "2"}}),
    json!({"blocks": {"write": "true"}, "default_pipeline": "p"}),
    json!({"index": {"number_of_shards": "2"}})
)]
#[case::given_in_the_request(
    json!({"index": {"blocks.read": true, "final_pipeline": "p", "priority": "1"}}),
    json!({"blocks.read": true, "final_pipeline": "p"}),
    json!({"index": {"priority": "1"}})
)]
#[case::flat(
    json!({"index.blocks.write": "true", "index.final_pipeline": "p", "index.priority": "1"}),
    json!({"index.blocks.write": "true", "index.final_pipeline": "p"}),
    json!({"index.priority": "1"})
)]
#[case::none(json!({"index": {}}), json!({}), json!({"index": {}}))]
fn what_a_copy_must_not_meet_leaves_the_create_body(
    #[case] settings: Value,
    #[case] taken: Value,
    #[case] kept: Value,
) {
    let mut body = json!({"settings": settings, "mappings": {}});
    assert_eq!(Value::from(take(&mut body)), taken);
    assert_eq!(body, json!({"settings": kept, "mappings": {}}));
}

#[rstest]
#[case::none(json!({"index.blocks.write": "true"}), json!({"index.blocks.write": "true", "index.blocks.read": null}))]
#[case::its_own(json!({"index.blocks.read": "true"}), json!({"index.blocks.read": "true"}))]
fn the_read_block_of_a_copy_is_lifted_unless_it_is_wanted(
    #[case] held: Value,
    #[case] settings: Value,
) {
    assert_eq!(
        Value::from(opened(held.as_object().unwrap().clone())),
        settings
    );
}

#[rstest]
#[case::block(json!({"blocks.write": true}), true)]
#[case::default_pipeline(json!({"default_pipeline": "p"}), true)]
#[case::final_pipeline(json!({"final_pipeline": "p"}), true)]
#[case::another(json!({"priority": 1}), false)]
fn an_index_that_has_one_has_its_documents(#[case] settings: Value, #[case] has: bool) {
    assert_eq!(any(&IndexSettings::parse(&settings).unwrap()), has);
}
