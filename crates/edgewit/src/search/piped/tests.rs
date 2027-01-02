use rstest::rstest;
use serde_json::json;

use super::*;

#[rstest]
#[case::nothing(r#"{ "size": 1 }"#, None, r#"{ "size": 1 }"#)]
#[case::empty("", None, "")]
#[case::a_name(r#"{"search_pipeline":"p","size":1}"#, Some(json!("p")), r#"{                      "size":1}"#)]
#[case::the_last(
    "{\"size\": 1,\n \"search_pipeline\": 5 }",
    Some(json!(5)),
    "{\"size\": 1 \n                      }"
)]
#[case::between(
    r#"{"a": 1, "search_pipeline": "p" , "size": 1}"#,
    Some(json!("p")),
    r#"{"a": 1,                          "size": 1}"#
)]
#[case::an_object(r#"{"search_pipeline":{}}"#, Some(json!({})), "{                    }")]
#[case::elsewhere(
    r#"{ "aggs": {"search_pipeline": {}} }"#,
    None,
    r#"{ "aggs": {"search_pipeline": {}} }"#
)]
#[case::refused_by_the_parser(
    r#"{ "search_pipeline": [1] }"#,
    None,
    r#"{ "search_pipeline": [1] }"#
)]
#[case::null(
    r#"{ "search_pipeline": null }"#,
    None,
    r#"{ "search_pipeline": null }"#
)]
#[case::no_json(r#"{"search_pipeline""#, None, r#"{"search_pipeline""#)]
fn the_pipeline_is_taken_out_and_the_rest_stays_as_it_was_sent(
    #[case] body: &str,
    #[case] own: Option<Value>,
    #[case] rest: &str,
) {
    let taken = take(Bytes::copy_from_slice(body.as_bytes()));
    assert_eq!(taken, (own, Bytes::copy_from_slice(rest.as_bytes())));
}

#[rstest]
#[case::a_hybrid(r#"{"query": {"hybrid": {"queries": []}}}"#, 1)]
#[case::an_agentic_one(r#"{"query": {"agentic": {"query_text": "q"}}}"#, 1)]
#[case::another(r#"{"query": {"match_all": {}}}"#, 0)]
#[case::a_field_called_so(r#"{"query": {"exists": {"field": "hybrid"}}}"#, 0)]
fn a_search_of_models_is_counted(#[case] body: &str, #[case] counted: usize) {
    assert_eq!(usage_of(body.as_bytes()).len(), counted);
}
