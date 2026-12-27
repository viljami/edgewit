//! What goes to the model and which options are refused, as OpenSearch 3.10.1 does it, unless a test says something else.

use rstest::rstest;

use super::*;

/// Lets `models` know what the model says that is asked by a processor under test: under `got` what it got, read as JSON
/// where that is JSON. The model `sizes` gives a vector for each item of `i`, the size of its text and 0.5.
pub(crate) fn answer(models: &mut Models) {
    for request in models.requests() {
        if request.model == "broken" {
            models.answer(request, Err(IndexError::illegal_argument("no such key")));
            continue;
        }
        let said = request.texts.iter().map(|text| {
            let payload: Value = serde_json::from_str(text).unwrap();
            let got = payload["parameters"].as_object().unwrap().iter();
            let read = |value: &Value| {
                let text = value.as_str().unwrap();
                serde_json::from_str(text).unwrap_or_else(|_| value.clone())
            };
            let got: Map<String, Value> = got
                .map(|(name, value)| (name.clone(), read(value)))
                .collect();
            let output = if request.model == "sizes" {
                let items = got["i"].as_array().unwrap().iter();
                let sizes = items.map(|item| {
                    json!({
                        "name": "sentence_embedding", "data_type": "FLOAT32",
                        "data": [item.as_str().unwrap().len(), 0.5],
                    })
                });
                sizes.collect()
            } else {
                json!([{"name": "response", "dataAsMap": {"got": got}}])
            };
            json!({"inference_results": [{"output": output, "status_code": 200}]})
        });
        let said = said.collect();
        models.answer(request, Ok(said));
    }
}

/// `options` with the model `m`.
pub(crate) fn options(options: &Value) -> Map<String, Value> {
    let mut all = json!({"model_id": "m"}).as_object().unwrap().clone();
    all.extend(options.as_object().unwrap().clone());
    all
}

fn parsed(given: &Value, is_search: bool) -> Result<Inference, IndexError> {
    let mut config = Config::new("ml_inference", None, options(given));
    Inference::parse(&mut config, is_search)
}

fn texts(pairs: &[(&str, &str)]) -> Texts {
    let pairs = pairs.iter();
    pairs
        .map(|(name, text)| ((*name).to_owned(), (*text).to_owned()))
        .collect()
}

#[rstest]
#[case::of_a_connector(json!({}), Ok(r#"{ "parameters": {"c":"k","i":"a"} }"#))]
#[case::config(json!({"model_input": r#"{"x": "${model_config.c}"}"#}), Ok(r#"{"x": "k"}"#))]
#[case::input(json!({"model_input": r#"{"x": "${input_map.i}", "y": "${input_map.c}"}"#}), Ok(r#"{"x": "a", "y": "${input_map.c}"}"#))]
#[case::local(json!({"function_name": "TEXT_EMBEDDING", "model_input": r#"{"text_docs": ["${ml_inference.i}", "${ml_inference.c}"]}"#}), Ok(r#"{"text_docs": ["a", "k"]}"#))]
#[case::no_json(json!({"model_input": "{\"x\": ${input_map.i}}"}), Err("Invalid payload: {\"x\": a}"))]
#[case::no_object(json!({"model_input": "5"}), Err("Invalid payload: 5"))]
fn the_template_makes_the_payload(#[case] given: Value, #[case] expected: Result<&str, &str>) {
    let mut given = given;
    given["model_config"] = json!({"c": "k"});
    let payload = parsed(&given, false)
        .unwrap()
        .payload(texts(&[("i", "a")]))
        .map_err(|refused| refused.reason);
    assert_eq!(payload.as_deref().map_err(String::as_str), expected);
}

#[test]
fn an_input_takes_the_place_of_a_config_with_its_name() {
    let inference = parsed(&json!({"model_config": {"i": {"a": 1}, "n": 2}}), true).unwrap();
    let payload = inference.payload(texts(&[("i", "x")])).unwrap();
    assert_eq!(payload, r#"{ "parameters": {"i":"x","n":"2"} }"#);
    let payload = inference.payload(Texts::new()).unwrap();
    assert_eq!(payload, r#"{ "parameters": {"i":"{\"a\":1}","n":"2"} }"#);
}

#[rstest]
#[case::sizes(json!({"input_map": [{"i": "a"}], "output_map": [{"a": "b"}, {"c": "d"}]}), "The length of output_map and the length of input_map do no match.")]
#[case::no_question(json!({"input_map": [], "output_map": [{"a": "b"}]}), "The length of output_map and the length of input_map do no match.")]
#[case::tasks(json!({"input_map": [{"i": "a"}, {"i": "b"}, {"i": "c"}], "max_prediction_tasks": 2}), "The number of prediction task setting in this process is 3. It exceeds the max_prediction_tasks of 2. Please reduce the size of input_map or increase max_prediction_tasks.")]
#[case::local(json!({"function_name": "text_embedding"}), "Please provide model input when using a local model in ML Inference Processor")]
fn options_of_an_ingest_pipeline_that_do_not_go_together(
    #[case] given: Value,
    #[case] reason: &str,
) {
    let refused = parsed(&given, false).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::Exception);
    let expected = format!("java.lang.IllegalArgumentException: {reason}");
    assert_eq!(refused.reason, expected);
}

#[rstest]
#[case::sizes(json!({"input_map": [{"i": "a"}, {"i": "b"}], "output_map": [{"a": "b"}]}), "when output_maps/optional_output_maps and input_maps/optional_input_maps are provided, their length needs to match. The input is in length of 2, while output_maps is in the length of 1. Please adjust mappings.")]
#[case::optional_sizes(json!({"optional_input_map": [{"i": "a"}], "output_map": [{"a": "b"}], "optional_output_map": [{"a": "b"}, {"a": "b"}]}), "when output_maps/optional_output_maps and input_maps/optional_input_maps are provided, their length needs to match. The input is in length of 1, while output_maps is in the length of 2. Please adjust mappings.")]
#[case::tasks(json!({"optional_input_map": [{"i": "a"}, {"i": "b"}], "max_prediction_tasks": 1}), "The number of prediction task setting in this process is 2. It exceeds the max_prediction_tasks of 1. Please reduce the size of input_map or optional_input_map or increase max_prediction_tasks.")]
#[case::local(json!({"function_name": "text_embedding"}), "Please provide model input when using a local model in ML Inference Processor")]
fn options_of_a_search_pipeline_that_do_not_go_together(
    #[case] given: Value,
    #[case] reason: &str,
) {
    let refused = parsed(&given, true).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalArgumentException);
    assert_eq!(refused.reason, reason);
}

#[test]
fn as_many_questions_as_allowed_are_fine() {
    let given = json!({"input_map": [{"i": "a"}, {"i": "b"}], "max_prediction_tasks": 2});
    assert_eq!(parsed(&given, false).unwrap().tasks.len(), 2);
}

/// Edgewit refuses at once what OpenSearch refuses when the processor runs.
#[rstest]
#[case::no_list(json!({"input_map": {}}), "[input_map] property isn't a list, but of type [java.util.HashMap]")]
#[case::no_objects(json!({"output_map": [1]}), "[output_map] must be a list of objects whose values are text")]
#[case::no_text(json!({"input_map": [{"i": 1}]}), "[input_map] must be a list of objects whose values are text")]
fn maps_are_lists_of_objects_with_text(#[case] given: Value, #[case] reason: &str) {
    let refused = parsed(&given, false).unwrap_err();
    assert_eq!(
        (refused.kind, refused.reason.as_str()),
        (ErrorKind::ParseException, reason)
    );
}

/// OpenSearch knows filters too.
#[test]
fn a_path_with_a_filter_is_refused() {
    let refused = parsed(&json!({"input_map": [{"i": "a[?(@.b)]"}]}), true).unwrap_err();
    let reason = "[a[?(@.b)]] is not a JSON path that Edgewit reads";
    assert_eq!(refused.reason, reason);
}
