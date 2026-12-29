use edgewit_core::error::ErrorKind;
use rstest::rstest;
use serde_json::{Value, json};

use super::*;

fn header(index: &str) -> Header {
    Header {
        index: index.to_owned(),
        names_indices: false,
        routing: None,
        search_type: None,
        options: Vec::new(),
        limit: None,
        phases: false,
        kept: None,
    }
}

/// What OpenSearch 3.10 searches for each header.
#[rstest]
#[case::nothing(json!({}), "logs")]
#[case::null(json!({"index": null}), "logs")]
#[case::a_name(json!({"index": "a"}), "a")]
#[case::names(json!({"index": ["a", "b"]}), "a,b")]
#[case::the_other_key(json!({"indices": ["a"]}), "a")]
#[case::a_number(json!({"index": 1}), "1")]
#[case::empty(json!({"index": ""}), "_all")]
fn a_header_names_its_indices(#[case] sent: Value, #[case] index: &str) {
    let expected = Header {
        names_indices: index != "logs" && index != "_all",
        ..header(index)
    };
    assert_eq!(read(&sent.to_string(), "logs").unwrap(), expected);
}

#[test]
fn an_empty_line_is_a_search_of_the_request_s_indices() {
    assert_eq!(read(" ", "logs").unwrap(), header("logs"));
}

#[rstest]
#[case::a_string(json!("all"), "all")]
#[case::a_list(json!(["open", "hidden"]), "open,hidden")]
fn wildcards_reach_hidden_indices_when_asked(#[case] states: Value, #[case] listed: &str) {
    let sent = json!({"index": "a*", "expand_wildcards": states}).to_string();
    let every = crate::wildcards::expanding(listed, "a*").unwrap();
    assert_ne!(every, "a*");
    let expected = Header {
        names_indices: true,
        ..header(&every)
    };
    assert_eq!(read(&sent, "logs").unwrap(), expected);
}

#[test]
fn routing_and_the_search_type_are_read_as_text() {
    let sent = json!({"routing": 1, "search_type": "dfs_query_then_fetch"}).to_string();
    let read = read(&sent, "logs").unwrap();
    assert_eq!(read.routing.as_deref(), Some("1"));
    assert_eq!(read.search_type.as_deref(), Some("dfs_query_then_fetch"));
}

#[rstest]
#[case::kept(json!({"request_cache": true}), Some(true))]
#[case::as_a_text(json!({"request_cache": "false"}), Some(false))]
#[case::not_said(json!({}), None)]
fn a_header_says_whether_the_answer_is_kept(#[case] sent: Value, #[case] kept: Option<bool>) {
    assert_eq!(read(&sent.to_string(), "logs").unwrap().kept, kept);
}

#[test]
fn index_options_are_kept_unless_they_are_empty() {
    let sent =
        json!({"ignore_unavailable": true, "allow_no_indices": "false", "ignore_throttled": ""});
    let given = |name: &str, value: &str| (name.to_owned(), value.to_owned());
    assert_eq!(
        read(&sent.to_string(), "logs").unwrap().options,
        [
            given("ignore_unavailable", "true"),
            given("allow_no_indices", "false")
        ]
    );
}

#[test]
fn options_without_an_effect_are_taken() {
    let sent = json!({
        "allow_partial_search_results": "false",
        "ccs_minimize_roundtrips": false,
        "preference": "_local",
    });
    assert_eq!(read(&sent.to_string(), "logs").unwrap(), header("logs"));
}

#[rstest]
#[case::text(json!("5ms"), json!("true"))]
#[case::number(json!(5), json!(true))]
fn a_limit_and_the_phases_are_read(#[case] limit: Value, #[case] phases: Value) {
    let sent = json!({"cancel_after_time_interval": limit, "phase_took": phases});
    let expected = Header {
        limit: Some(cancel::Limit(Some(Duration::from_millis(5)))),
        phases: true,
        ..header("logs")
    };
    assert_eq!(read(&sent.to_string(), "logs").unwrap(), expected);
}

/// OpenSearch 3.10's refusals, and the cause it gives.
#[rstest]
#[case::cache(json!({"request_cache": "x"}), "Could not convert [request_cache] to boolean", Some("x"))]
#[case::cache_empty(json!({"request_cache": ""}), "Could not convert [request_cache] to boolean", Some(""))]
#[case::partial(json!({"allow_partial_search_results": 1}), "Could not convert [null] to boolean", Some("1"))]
#[case::unavailable(json!({"ignore_unavailable": ["a"]}), "Could not convert [ignore_unavailable] to boolean", Some("[a]"))]
#[case::roundtrips(json!({"ccs_minimize_roundtrips": "x"}), "Failed to parse value [x] as only [true] or [false] are allowed.", None)]
#[case::took(json!({"phase_took": {"a": 1}}), "Failed to parse value [{a=1}] as only [true] or [false] are allowed.", None)]
#[case::cancel(json!({"cancel_after_time_interval": "x"}), "failed to parse setting [XContentMapValues.nodeTimeValue] with value [x] as a time value: unit is missing or unrecognized", None)]
#[case::states(json!({"expand_wildcards": 1}), "No valid expand wildcard value [1]", None)]
#[case::key(json!({"size": 1}), "key [size] is not supported in the metadata section", None)]
#[case::no_object(json!([1]), "the header must be an object", None)]
fn a_header_with_a_mistake_is_refused(
    #[case] sent: Value,
    #[case] reason: &str,
    #[case] refused: Option<&str>,
) {
    let error = read(&sent.to_string(), "logs").unwrap_err();
    assert_eq!(error.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(error.reason, reason);
    let cause = error.detail.and_then(|detail| detail.caused_by);
    assert_eq!(
        cause.map(|cause| cause.reason),
        refused.map(|text| format!(
            "Failed to parse value [{text}] as only [true] or [false] are allowed."
        ))
    );
}
