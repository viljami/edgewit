use rstest::rstest;
use serde_json::{Value, json};

use crate::rollup::search::query::tests::rewritten;

/// A name is replaced where it is the whole name of a field.
#[rstest]
#[case::one("s:a", "s.terms:a")]
#[case::twice("s:a OR s:b", "s.terms:a OR s.terms:b")]
#[case::end_of_another("as:1 AND s:2", "as.terms:1 AND s.terms:2")]
#[case::group("s:(a OR b)", "s.terms:(a OR b)")]
#[case::there("_exists_:s AND _exists_:as", "_exists_:s.terms AND _exists_:as.terms")]
#[case::there_in_brackets("(_exists_:s)", "(_exists_:s.terms)")]
#[case::beginning_of_another(
    "_exists_:as AND _exists_:s",
    "_exists_:as.terms AND _exists_:s.terms"
)]
#[case::with_the_same_beginning(
    "_exists_:s2 AND _exists_:s",
    "_exists_:s2.terms AND _exists_:s.terms"
)]
#[case::everything("*:*", "*:*")]
fn a_text_names_the_fields_of_the_job(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(
        rewritten(&json!({"query_string": {"query": text}})),
        Ok(json!({"query_string": {"query": expected}}))
    );
}

#[rstest]
#[case::one(json!({"fields": "s"}), json!({"fields": "s.terms"}))]
#[case::boosted(json!({"fields": ["s^2", "as"]}), json!({"fields": ["s.terms^2", "as.terms"]}))]
#[case::by_default(json!({"default_field": "s"}), json!({"default_field": "s.terms"}))]
fn fields_beside_a_text_are_those_of_the_job(
    #[case] mut given: Value,
    #[case] mut expected: Value,
) {
    given["query"] = json!("a");
    expected["query"] = json!("a");
    assert_eq!(
        rewritten(&json!({ "query_string": given })),
        Ok(json!({ "query_string": expected }))
    );
}
