use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Routes, of_document};
use crate::{alias::Alias, catalog::IndexMeta};

/// Indices `a` and `b`: `a` has the alias `one` with the routing `1`, and both have `two` with the search routing `1,2`
/// in `a` alone, and `plain`.
fn indices() -> BTreeMap<String, IndexMeta> {
    let parse = |body: Value| Alias::parse("x", &body).unwrap();
    let mut a = IndexMeta::new("a").unwrap();
    a.aliases = BTreeMap::from([
        ("one".to_owned(), parse(json!({"routing": "1"}))),
        ("two".to_owned(), parse(json!({"search_routing": "1,2"}))),
        ("empty".to_owned(), parse(json!({"routing": ""}))),
        ("plain".to_owned(), Alias::default()),
    ]);
    let mut b = IndexMeta::new("b").unwrap();
    b.aliases = BTreeMap::from([
        ("two".to_owned(), Alias::default()),
        ("plain".to_owned(), Alias::default()),
    ]);
    BTreeMap::from([("a".to_owned(), a), ("b".to_owned(), b)])
}

#[rstest]
#[case::an_index("a", None, json!({}))]
#[case::an_index_with_routing("a", Some("3,4"), json!({"a": ["3", "4"]}))]
#[case::an_alias("one", None, json!({"a": ["1"]}))]
#[case::an_alias_in_one_of_its_indices("two", None, json!({"a": ["1", "2"]}))]
#[case::the_routing_narrows_an_alias("two", Some("2,3"), json!({"a": ["2"], "b": ["2", "3"]}))]
#[case::nothing_in_common_reads_all("one", Some("2"), json!({}))]
#[case::aliases_add_up("one,two", None, json!({"a": ["1", "2"]}))]
#[case::the_index_too("one,a", None, json!({}))]
#[case::the_index_too_with_routing("a,one", Some("3"), json!({"a": ["3"]}))]
#[case::an_alias_without_routing_too("one,plain", None, json!({}))]
#[case::an_empty_alias_routing_is_none("empty", None, json!({}))]
#[case::a_pattern_follows_no_alias("on*", None, json!({}))]
#[case::a_pattern_too("one,tw*", Some("9"), json!({"a": ["9"]}))]
#[case::every_index("*", None, json!({}))]
#[case::without_the_index("one,a*,-a", None, json!({"a": ["1"]}))]
#[case::without_the_alias("one,a*,-one", None, json!({}))]
#[case::without_an_alias("one,p*,-plain", None, json!({"a": ["1"]}))]
#[case::all("_all", Some("1"), json!({"a": ["1"], "b": ["1"]}))]
#[case::an_empty_routing_reads_nothing("a", Some(""), json!({"a": []}))]
fn a_search_follows_its_aliases(
    #[case] expr: &str,
    #[case] given: Option<&str>,
    #[case] expected: Value,
) {
    let Routes(mut routes) = Routes::new(&indices(), expr, given);
    if expr != "_all" && expr != "two" {
        // What the search does not reach does not matter.
        routes.remove("b");
    }
    assert_eq!(json!(routes), expected);
}

#[rstest]
#[case::no_routing("plain", None, Ok(None))]
#[case::its_own("plain", Some("9"), Ok(Some("9")))]
#[case::the_alias("one", None, Ok(Some("1")))]
#[case::both_the_same("one", Some("1"), Ok(Some("1")))]
#[case::the_index_has_none("a", Some("9"), Ok(Some("9")))]
#[case::a_search_routing_places_nothing("two", None, Ok(None))]
#[case::another(
    "one",
    Some("2"),
    Err(
        "Alias [one] has index routing associated with it [1], and was provided with routing value [2], rejecting operation"
    )
)]
fn a_document_takes_the_routing_of_its_alias(
    #[case] name: &str,
    #[case] given: Option<&str>,
    #[case] expected: Result<Option<&str>, &str>,
) {
    let found = of_document(&indices()["a"], name, given).map_err(|error| error.reason);
    let expected = expected
        .map(|routing| routing.map(str::to_owned))
        .map_err(str::to_owned);
    assert_eq!(found, expected);
}

#[rstest]
#[case::routing(json!({"routing": "1"}), json!({"index_routing": "1", "search_routing": "1"}))]
#[case::a_number(json!({"routing": 5}), json!({"index_routing": "5", "search_routing": "5"}))]
#[case::the_specific_wins(
    json!({"search_routing": "a,b", "routing": "r", "index_routing": "i"}),
    json!({"index_routing": "i", "search_routing": "a,b"})
)]
#[case::null_is_none(json!({"routing": null}), json!({}))]
fn a_routing_is_read_and_shown(#[case] body: Value, #[case] shown: Value) {
    assert_eq!(Alias::parse("x", &body).unwrap().render(), shown);
}

#[rstest]
#[case::several(json!({"routing": "1,2"}), "alias [x] has several index routing values associated with it")]
#[case::not_text(json!({"search_routing": ["1"]}), "[search_routing] of alias [x] must be a string")]
fn bad_routings_are_refused(#[case] body: Value, #[case] reason: &str) {
    assert_eq!(Alias::parse("x", &body).unwrap_err().reason, reason);
}
