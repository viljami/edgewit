//! What a pipeline is made of. The compat tests (`search_pipelines.rs`) have what OpenSearch refuses, word for word.

use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::error::ErrorKind;

/// The search `{"size": 1}` after `body`'s request processors.
fn changed(body: &Value) -> Result<Value, IndexError> {
    let mut search = json!({"size": 1}).as_object().unwrap().clone();
    let pipeline = Pipeline::parse("p", body, None)?;
    pipeline.before(&mut search, &mut State::default(), 0)?;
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
    let answer = |ignored: bool| -> Result<Value, IndexError> {
        let body = json!({"response_processors": [
            {"truncate_hits": {"ignore_failure": ignored}},
            {"rename_field": {"field": "a", "target_field": "b"}},
        ]});
        let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": 1}}]}});
        let pipeline = Pipeline::parse("p", &body, None).unwrap();
        let mut context = Context {
            state: &State::default(),
            search: &Map::new(),
            models: &mut Models::default(),
            used: &mut Vec::new(),
            watch: &mut Watch::default(),
        };
        let waits = pipeline.after(&mut answer, &mut context, 0)?;
        assert_eq!(waits, None);
        Ok(answer)
    };
    let renamed = json!({"hits": {"hits": [{"_id": "1", "_source": {"b": 1}}]}});
    assert_eq!(answer(true).unwrap(), renamed);
    assert_eq!(
        answer(false).unwrap_err().kind,
        ErrorKind::IllegalStateException
    );
}

#[test]
fn an_answer_waits_at_the_processor_that_asks_a_model_and_goes_on_there() {
    let rerank = json!({"rerank": {
        "ml_opensearch": {"model_id": "m"}, "context": {"document_fields": ["b"]},
    }});
    let rename = |field: &str, target: &str| json!({"rename_field": {"field": field, "target_field": target}});
    let body = json!({"response_processors": [rename("a", "b"), rerank, rename("b", "c")]});
    let pipeline = Pipeline::parse("p", &body, None).unwrap();
    let search = json!({"ext": {"rerank": {"query_context": {"query_text": "q"}}}});
    let mut context = Context {
        state: &State::default(),
        search: search.as_object().unwrap(),
        models: &mut Models::default(),
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    let mut answer = json!({"hits": {"hits": [{"_id": "1", "_source": {"a": "x"}}]}});
    let waits = pipeline.after(&mut answer, &mut context, 0).unwrap();
    assert_eq!(waits, Some(1));
    assert_eq!(answer["hits"]["hits"][0]["_source"], json!({"b": "x"}));
    let [request] = context.models.requests().try_into().unwrap();
    context.models.answer(request, Ok(vec![json!(0.5)]));
    let waits = pipeline.after(&mut answer, &mut context, 1).unwrap();
    assert_eq!(waits, None);
    let hit = json!({"_id": "1", "_score": 0.5, "_source": {"c": "x"}});
    assert_eq!(answer["hits"]["hits"], json!([hit]));
}

#[test]
fn a_processor_of_another_kind_or_with_options_that_are_no_map_is_refused() {
    let refused = |body: Value| Pipeline::parse("p", &body, None).unwrap_err();
    let unmapped = refused(json!({"request_processors": [{"oversample": 3}]}));
    assert_eq!(unmapped.kind, ErrorKind::ParseException);
    assert!(unmapped.reason.contains("[oversample] isn't a map"));
    for (list, kind) in [
        ("request_processors", "zork"),
        ("response_processors", "zork"),
        ("phase_results_processors", "oversample"),
    ] {
        let refused = refused(json!({list: [{kind: {}}]}));
        assert_eq!(refused.reason, format!("Invalid processor type {kind}"));
    }
}

/// The model for a query of `v`, from the `neural_query_enricher`s with `options`.
fn model(options: &[Value]) -> Result<Option<String>, String> {
    let enrichers: Vec<Value> = options
        .iter()
        .map(|options| json!({"neural_query_enricher": options}))
        .collect();
    let pipeline = Pipeline::parse("p", &json!({"request_processors": enrichers}), None);
    let model = pipeline.and_then(|pipeline| pipeline.model_for("v"));
    model.map_err(|error| error.reason)
}

#[rstest]
#[case::none(&[], Ok(None))]
#[case::for_all(&[json!({"default_model_id": "m"})], Ok(Some("m")))]
#[case::for_the_field(&[json!({"default_model_id": "m", "neural_field_default_id": {"v": "n"}})], Ok(Some("n")))]
#[case::for_another_field(&[json!({"default_model_id": "m", "neural_field_default_id": {"w": "n"}})], Ok(Some("m")))]
#[case::the_first(&[json!({"default_model_id": "m"}), json!({"default_model_id": "n"})], Ok(Some("m")))]
#[case::not_for_the_field(&[json!({"neural_field_default_id": {"w": "n"}})], Err("model id must be provided in neural query or a default model id must be set in search request processor"))]
#[case::ignored(&[json!({"neural_field_default_id": {"w": "n"}, "ignore_failure": true})], Ok(None))]
#[case::nothing(&[json!({})], Err("model Id or neural info map either of them should be provided"))]
#[case::wrong(&[json!({"default_model_id": 5})], Err("[default_model_id] property isn't a string, but of type [java.lang.Integer]"))]
fn a_pipeline_gives_neural_queries_their_model(
    #[case] options: &[Value],
    #[case] expected: Result<Option<&str>, &str>,
) {
    let expected = expected
        .map(|model| model.map(str::to_owned))
        .map_err(str::to_owned);
    assert_eq!(model(options), expected);
}

#[test]
fn an_enricher_leaves_the_search_as_it_is() {
    let body =
        json!({"request_processors": [{"neural_query_enricher": {"default_model_id": "m"}}]});
    assert_eq!(changed(&body).unwrap(), json!({"size": 1}));
}
