//! What a search can say about its user.

use std::collections::BTreeMap;

use rstest::rstest;

use super::Ubi;
use crate::{
    error::{ErrorKind, IndexError},
    json_tree,
    search::request::search,
};

/// What the search `{"ext": {"ubi": …}}` says.
fn read(ubi: &str) -> Result<Option<Ubi>, IndexError> {
    let body = json_tree::parse(&format!(r#"{{"ext": {{"ubi": {ubi}}}}}"#)).unwrap();
    search(Some(&body), None, None).map(|request| request.ubi.map(|ubi| *ubi))
}

#[test]
fn all_that_a_search_says() {
    let ubi = read(
        r#"{"query_id": "q", "user_query": "hat", "client_id": "c", "application": "app",
            "object_id_field": "sku", "query_attributes": {"a": "x", "b": 5, "c": true}}"#,
    );
    let attributes = [("a", "x"), ("b", "5"), ("c", "true")];
    let attributes = attributes.map(|(name, value)| (name.to_owned(), value.to_owned()));
    assert_eq!(
        ubi.unwrap(),
        Some(Ubi {
            query_id: Some("q".into()),
            user_query: Some("hat".into()),
            client_id: Some("c".into()),
            application: Some("app".into()),
            object_id_field: Some("sku".into()),
            query_attributes: BTreeMap::from(attributes),
        })
    );
}

#[test]
fn a_search_need_not_say_anything() {
    assert_eq!(read("{}").unwrap(), Some(Ubi::default()));
}

#[rstest]
#[case::a_number(
    r#"{"query_id": 5}"#,
    "[ubi] query_id doesn't support values of type: VALUE_NUMBER"
)]
#[case::null(
    r#"{"client_id": null}"#,
    "[ubi] client_id doesn't support values of type: VALUE_NULL"
)]
#[case::attributes_as_text(
    r#"{"query_attributes": "a"}"#,
    "[ubi] query_attributes doesn't support values of type: VALUE_STRING"
)]
#[case::a_part_that_there_is_not(r#"{"zz": 1}"#, "[ubi] unknown field [zz]")]
#[case::an_attribute_without_text(
    r#"{"query_attributes": {"a": null}}"#,
    "[ubi] failed to parse field [query_attributes]"
)]
#[case::no_object("5", "[ubi] Expected START_OBJECT but was: VALUE_NUMBER")]
fn what_cannot_be_read(#[case] ubi: &str, #[case] reason: &str) {
    let refused = read(ubi).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::XContentParseException);
    assert!(refused.reason.ends_with(reason), "{}", refused.reason);
}
