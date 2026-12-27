//! What becomes of a search. The errors and the windows are those of OpenSearch 3.10.1.

use rstest::rstest;

use super::*;

fn parsed(options: &Value) -> Result<Box<dyn Step>, IndexError> {
    let options = options.as_object().unwrap().clone();
    parse(&mut Config::new(
        "neural_sparse_two_phase_processor",
        None,
        options,
    ))
}

/// `search` after the processor with these parameters.
fn after(parameters: &Value, search: &Value) -> Result<Value, String> {
    let step = parsed(&json!({"two_phase_parameter": parameters})).unwrap();
    let mut body = search.as_object().unwrap().clone();
    let ran = step.run(&mut body, &mut State::default());
    ran.map_err(|refused| refused.reason)?;
    Ok(body.into())
}

fn sparse(params: &Value) -> Value {
    json!({"neural_sparse": {"e": params}})
}

#[test]
fn a_query_is_asked_by_its_strongest_words_and_the_best_hits_by_the_others() {
    let query = sparse(&json!({"query_text": "x", "model_id": "m", "boost": 2, "_name": "n"}));
    let search = json!({"query": query, "size": 3});
    let part = |is_strong: bool| json!(["max_ratio", 0.5, is_strong]);
    let expected = json!({
        "query": sparse(&json!({
            "query_text": "x", "model_id": "m", "boost": 2, "_name": "n", "_edgewit_part": part(true)
        })),
        "size": 3,
        "rescore": [{"window_size": 15, "query": {"rescore_query": {"bool": {
            "should": [sparse(&json!({
                "query_text": "x", "model_id": "m", "boost": 2.0, "_edgewit_part": part(false)
            }))],
            "boost": 1.0,
        }}}}],
    });
    assert_eq!(after(&json!({"prune_ratio": 0.5}), &search), Ok(expected));
}

#[test]
fn queries_in_should_are_split_with_the_boosts_around_them() {
    let one = |boost: f64| sparse(&json!({"query_text": "x", "boost": boost}));
    let search = json!({"query": {"bool": {
        "boost": 2,
        "should": [one(3.0), {"bool": {"should": one(0.5), "boost": 4}}, {"match_all": {}}],
        "must": [one(1.0)],
        "filter": [one(1.0)],
    }}});
    let after = after(&json!({}), &search).unwrap();
    let others = after["rescore"][0]["query"]["rescore_query"]["bool"]["should"].as_array();
    let boosts = others
        .unwrap()
        .iter()
        .map(|other| &other["neural_sparse"]["e"]["boost"]);
    assert_eq!(boosts.collect::<Vec<_>>(), [&json!(6.0), &json!(4.0)]);
    let is_split = |query: &Value| query["neural_sparse"]["e"].get("_edgewit_part").is_some();
    let bool = &after["query"]["bool"];
    assert!(is_split(&bool["should"][0]) && is_split(&bool["should"][1]["bool"]["should"]));
    assert!(!is_split(&bool["must"][0]) && !is_split(&bool["filter"][0]));
}

#[rstest]
#[case::one(json!({"window_size": 5, "query": {"rescore_query": {}, "query_weight": 0.5}}), 0.5)]
#[case::two(json!([{"query": {"query_weight": 0.5}}, {"query": {"query_weight": "0.5"}}]), 0.25)]
#[case::without_a_weight(json!([{"query": {}}]), 1.0)]
fn it_comes_after_the_rescores_of_the_search(#[case] own: Value, #[case] boost: f64) {
    let query = sparse(&json!({"query_text": "x"}));
    let after = after(&json!({}), &json!({"query": query, "rescore": own})).unwrap();
    let rescores = after["rescore"].as_array().unwrap();
    let count = own.as_array().map_or(1, Vec::len);
    assert_eq!(rescores.len(), count + 1);
    assert_eq!(rescores[0], own.get(0).cloned().unwrap_or(own));
    assert_eq!(rescores[count]["window_size"], 50);
    assert_eq!(
        rescores[count]["query"]["rescore_query"]["bool"]["boost"],
        boost
    );
}

#[rstest]
#[case::another_query(json!({"query": {"match_all": {}}}))]
#[case::no_query(json!({"size": 1}))]
#[case::by_a_field(json!({"query": sparse(&json!({"query_text": "x"})), "sort": "n"}))]
#[case::by_two(json!({"query": sparse(&json!({"query_text": "x"})), "sort": ["_score", "n"]}))]
#[case::worst_first(json!({"query": sparse(&json!({"query_text": "x"})), "sort": {"_score": "asc"}}))]
#[case::worst_first_by_options(json!({"query": sparse(&json!({"query_text": "x"})), "sort": [{"_score": {"order": "asc"}}]}))]
fn other_searches_stay(#[case] search: Value) {
    assert_eq!(after(&json!({}), &search), Ok(search));
}

#[rstest]
#[case::name(json!("_score"))]
#[case::list(json!(["_score"]))]
#[case::empty(json!([]))]
#[case::object(json!([{"_score": {"order": "DESC"}}]))]
#[case::short(json!({"_score": "desc"}))]
fn a_sort_by_score_is_as_good_as_none(#[case] sort: Value) {
    let query = sparse(&json!({"query_text": "x"}));
    let after = after(&json!({}), &json!({"query": query, "sort": sort})).unwrap();
    assert!(after["rescore"].is_array());
}

#[rstest]
#[case::off(json!({"enabled": false}))]
#[case::no_ratio(json!({"two_phase_parameter": {"prune_ratio": 0}}))]
fn it_can_be_switched_off(#[case] options: Value) {
    let search = json!({"query": sparse(&json!({"query_text": "x"}))});
    let mut body = search.as_object().unwrap().clone();
    let step = parsed(&options).unwrap();
    step.run(&mut body, &mut State::default()).unwrap();
    assert_eq!(Value::Object(body), search);
}

#[rstest]
#[case::the_most(10, true)]
#[case::one_more(11, false)]
fn the_window_has_a_limit(#[case] size: u64, #[case] fits: bool) {
    let search = json!({"query": sparse(&json!({"query_text": "x"})), "size": size});
    let after = after(&json!({"max_window_size": 50}), &search);
    let refused = "The two-phase window size of neural_sparse_two_phase_processor should be [0,50], but get the value of 55";
    match after {
        Ok(_) => assert!(fits),
        Err(reason) => assert_eq!((reason.as_str(), fits), (refused, false)),
    }
}

#[rstest]
#[case::expansion(json!({"expansion_rate": 0.5}), "The two_phase_parameter.expansion_rate must >= 1.0. Received: 0.500000")]
#[case::window(json!({"max_window_size": 49}), "The two_phase_parameter.max_window_size must >= 50. Received: \n49")]
#[case::prune_type(json!({"prune_type": "x"}), "Unknown prune type: x")]
#[case::ratio(json!({"prune_ratio": 1}), "Illegal prune_ratio 1.000000 for prune_type: max_ratio. prune_ratio should be in the range [0, 1).")]
fn wrong_parameters_are_refused(#[case] parameters: Value, #[case] expected: &str) {
    let refused = parsed(&json!({"two_phase_parameter": parameters})).unwrap_err();
    assert_eq!(refused.reason, expected);
}

#[test]
fn the_least_parameters_are_taken() {
    let least = json!({"two_phase_parameter": {"expansion_rate": 1, "max_window_size": 50}});
    assert!(parsed(&least).is_ok());
}

#[rstest]
#[case::zero(json!({"a": 0, "b": 1}))]
#[case::negative(json!({"a": -1}))]
#[case::text(json!({"a": "-1"}))]
fn weights_that_are_not_above_0_are_refused(#[case] words: Value) {
    let wrong = sparse(&json!({"query_tokens": words}));
    for query in [
        wrong.clone(),
        json!({"bool": {"should": wrong}}),
        json!({"bool": {"should": [wrong]}}),
    ] {
        let refused = after(&json!({}), &json!({"query": query})).unwrap_err();
        assert_eq!(refused, "Pruned values must be positive");
    }
}
