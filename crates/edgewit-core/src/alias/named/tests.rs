use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::named;
use crate::{alias::Alias, catalog::IndexMeta};

fn indices() -> BTreeMap<String, IndexMeta> {
    let filter = |field: &str| {
        let body = json!({"filter": {"term": {field: 1}}});
        Alias::parse("x", &body).unwrap()
    };
    let mut a = IndexMeta::new("a").unwrap();
    a.aliases = BTreeMap::from([
        ("one".to_owned(), filter("x")),
        ("other".to_owned(), filter("y")),
        ("plain".to_owned(), Alias::default()),
    ]);
    let b = IndexMeta::new("b").unwrap();
    BTreeMap::from([("a".to_owned(), a), ("b".to_owned(), b)])
}

/// What OpenSearch 3.10 shows for the same aliases.
#[rstest]
#[case::the_index("a", json!([]), Value::Null)]
#[case::an_alias("one", json!(["one"]), json!({"term": {"x": 1}}))]
#[case::two_filters("other,one", json!(["one", "other"]), json!({"bool": {"should": [{"term": {"x": 1}}, {"term": {"y": 1}}]}}))]
#[case::one_without_a_filter("one,plain", json!(["one", "plain"]), Value::Null)]
#[case::the_index_too("one,a", json!(["one"]), Value::Null)]
#[case::a_pattern_over_aliases("o*", json!(["one", "other"]), json!({"bool": {"should": [{"term": {"x": 1}}, {"term": {"y": 1}}]}}))]
#[case::every_index("_all", json!([]), Value::Null)]
#[case::without_the_index("one,a*,-a", json!(["one"]), json!({"term": {"x": 1}}))]
#[case::without_an_alias("o*,-other", json!(["one"]), json!({"term": {"x": 1}}))]
#[case::without_the_plain_alias("one,p*,-plain", json!(["one"]), json!({"term": {"x": 1}}))]
fn an_expression_reaches_an_index(
    #[case] expr: &str,
    #[case] aliases: Value,
    #[case] filter: Value,
) {
    let mut found = named(&indices(), expr);
    let a = found.remove("a").unwrap();
    assert_eq!(json!(a.aliases), aliases);
    assert_eq!(a.filter.unwrap_or_default(), filter);
}

#[test]
fn an_index_no_part_reaches_is_not_there() {
    let found = named(&indices(), "one,c");
    assert_eq!(found.into_keys().collect::<Vec<_>>(), ["a"]);
}
