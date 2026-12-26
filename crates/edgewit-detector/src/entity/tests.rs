use rstest::rstest;

use super::*;

fn categories() -> Vec<String> {
    vec!["host".into(), "port".into()]
}

fn entity() -> Entity {
    Entity(vec![
        ("host".into(), "a".into()),
        ("port".into(), "80".into()),
    ])
}

#[rstest]
#[case::as_opensearch_shows_it(json!([{"name": "port", "value": "80"}, {"name": "host", "value": "a"}]))]
#[case::as_an_object(json!({"host": "a", "port": "80"}))]
fn an_entity_is_read_from_a_request(#[case] value: Value) {
    assert_eq!(Entity::parse(&categories(), &value), Ok(entity()));
}

#[rstest]
#[case::without_one_of_its_values(&["host", "port"], json!({"host": "a"}))]
#[case::of_a_detector_without_categories(&[], json!({"host": "a"}))]
fn an_entity_needs_a_value_for_each_category(#[case] categories: &[&str], #[case] value: Value) {
    let categories: Vec<String> = categories.iter().map(ToString::to_string).collect();
    let refusal = Entity::parse(&categories, &value).expect_err("a refusal");
    assert_eq!(
        refusal.reason,
        "Please specify a value for each category field of the entity"
    );
}

#[test]
fn a_bucket_gives_an_entity_its_documents_and_its_shape() {
    let found = Entity::of_key(&categories(), &json!({"port": 80, "host": "a"}));
    assert_eq!(found, entity());
    let terms: Vec<Value> = found.terms().collect();
    assert_eq!(
        terms,
        [
            json!({"term": {"host": {"value": "a"}}}),
            json!({"term": {"port": {"value": "80"}}})
        ]
    );
    let shown = json!([{"name": "host", "value": "a"}, {"name": "port", "value": "80"}]);
    assert_eq!(found.render(), shown);
}
