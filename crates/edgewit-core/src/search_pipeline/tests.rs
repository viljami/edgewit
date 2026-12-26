//! What a pipeline is made of. The compat tests (`search_pipelines.rs`) have what OpenSearch refuses, word for word.

use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

/// The search `{"size": 1}` after `body`'s request processors.
fn changed(body: &Value) -> Result<Value, IndexError> {
    let mut search = json!({"size": 1}).as_object().unwrap().clone();
    let pipeline = Pipeline::parse("p", body)?;
    pipeline.before(&mut search, &mut State::default())?;
    Ok(Value::Object(search))
}

#[test]
fn processors_run_in_their_order_and_an_object_holds_several() {
    let twice = json!({"oversample": {"sample_factor": 2}});
    let one_and_a_half = json!({
        "oversample": {"sample_factor": 1.5},
        "filter_query": {"query": {"match_all": {}}},
    });
    let body = json!({"request_processors": [twice, one_and_a_half]});
    let expected = json!({"size": 3, "query": {"bool": {"filter": [{"match_all": {}}]}}});
    assert_eq!(changed(&body).unwrap(), expected);
}

#[test]
fn lists_that_are_null_or_empty_change_nothing() {
    let body = json!({
        "description": null, "version": null, "request_processors": null, "response_processors": [],
        "phase_results_processors": [],
    });
    assert_eq!(changed(&body).unwrap(), json!({"size": 1}));
}

#[test]
fn a_failure_is_ignored_when_the_processor_says_so() {
    let answer = |ignored: bool| {
        let body = json!({"response_processors": [
            {"truncate_hits": {"ignore_failure": ignored}},
            {"rename_field": {"field": "a", "target_field": "b"}},
        ]});
        let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": 1}}]}});
        let pipeline = Pipeline::parse("p", &body).unwrap();
        pipeline
            .after(&mut answer, &State::default())
            .map(|()| answer)
    };
    let renamed = json!({"hits": {"hits": [{"_id": "1", "_source": {"b": 1}}]}});
    assert_eq!(answer(true).unwrap(), renamed);
    assert_eq!(
        answer(false).unwrap_err().kind,
        ErrorKind::IllegalStateException
    );
}

#[test]
fn a_processor_of_another_kind_or_with_options_that_are_no_map_is_refused() {
    let refused = |body: Value| Pipeline::parse("p", &body).unwrap_err();
    let unmapped = refused(json!({"request_processors": [{"oversample": 3}]}));
    assert_eq!(unmapped.kind, ErrorKind::ParseException);
    assert!(unmapped.reason.contains("[oversample] isn't a map"));
    for (list, kind) in [
        ("request_processors", "script"),
        ("response_processors", "rerank"),
        ("phase_results_processors", "oversample"),
    ] {
        let refused = refused(json!({list: [{kind: {}}]}));
        assert_eq!(refused.reason, format!("Invalid processor type {kind}"));
    }
}
