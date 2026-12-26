use rstest::rstest;
use serde_json::{Value, json};

use crate::search_pipeline::{Pipeline, State};

fn run(params: &Value, body: &Value) -> Result<Value, String> {
    let step = json!({"neural_sparse_two_phase_processor": params});
    let pipeline = Pipeline::parse("p", &json!({"request_processors": [step]}));
    let pipeline = pipeline.map_err(|error| error.reason)?;
    let mut body = body.as_object().unwrap().clone();
    let ran = pipeline.before(&mut body, &mut State::default());
    ran.map_err(|error| error.reason)?;
    Ok(body.into())
}

fn sparse(tokens: &Value, boost: &str) -> Value {
    json!({"neural_sparse": {"f": {"query_tokens": tokens, "boost": boost}}})
}

/// The search that looks for `heavy` first, and scores the best hits by `light` too.
#[test]
fn a_search_is_split() {
    let query = |tokens: Value| json!({"neural_sparse": {"f": {"query_tokens": tokens}}});
    let body = json!({"query": query(json!({"a": 1, "b": 0.4, "c": 0.39})), "size": 7});
    let later = json!({"bool": {"should": [sparse(&json!({"c": "0.39"}), "1.0")], "boost": "1.0"}});
    let expected = json!({
        "query": query(json!({"a": "1.0", "b": "0.4"})),
        "size": 7,
        "rescore": [{"window_size": 35, "query": {"rescore_query": later}}],
    });
    assert_eq!(run(&json!({}), &body), Ok(expected));
}

/// Edgewit's reasons for what OpenSearch answers with Java's `class_cast_exception`, `null_pointer_exception` or an error of
/// the server.
#[rstest]
#[case::text(json!({"prune_ratio": "0.5"}), "[two_phase_parameter.prune_ratio] property isn't a number, but of type [java.lang.String]")]
#[case::null(json!({"expansion_rate": null}), "[two_phase_parameter.expansion_rate] property isn't a number, but of type [null]")]
#[case::text_for_a_window(json!({"max_window_size": "60"}), "[two_phase_parameter.max_window_size] property isn't a number, but of type [java.lang.String]")]
#[case::no_kind(json!({"prune_type": null}), "Unknown prune type: null")]
fn a_parameter_of_another_type_is_refused(#[case] params: Value, #[case] why: &str) {
    let params = json!({"two_phase_parameter": params});
    assert_eq!(run(&params, &json!({})), Err(why.to_owned()));
}

/// A search that stays as it is.
#[rstest]
#[case::by_a_field(json!({"sort": "n"}))]
#[case::the_worst_first(json!({"sort": {"_score": {"order": "asc"}}}))]
#[case::by_two(json!({"sort": ["_score", "n"]}))]
#[case::a_mistake(json!({"query": {"neural_sparse": {"f": {"query_tokens": {"a": 1}, "nope": 1}}}}))]
#[case::no_should(json!({"query": {"bool": {"filter": [{"neural_sparse": {"f": {"query_tokens": {"a": 1}}}}]}}}))]
fn a_search_is_left_alone(#[case] body: Value) {
    let mut search =
        json!({"query": {"neural_sparse": {"f": {"query_tokens": {"a": 1, "b": 0.1}}}}});
    for (name, value) in body.as_object().unwrap() {
        search[name] = value.clone();
    }
    assert_eq!(run(&json!({}), &search), Ok(search));
}

#[rstest]
#[case::no_sort(json!([]))]
#[case::null(Value::Null)]
#[case::name(json!("_score"))]
#[case::object(json!([{"_score": {}}]))]
#[case::order(json!({"_score": "DESC"}))]
#[case::order_in_an_object(json!([{"_score": {"order": "desc"}}]))]
fn the_best_first_is_split(#[case] sort: Value) {
    let query = json!({"neural_sparse": {"f": {"query_tokens": {"a": 1, "b": 0.1}}}});
    let split = run(&json!({}), &json!({"query": query, "sort": sort})).unwrap();
    assert_eq!(split["rescore"][0]["window_size"], 50);
}

/// The tokens of a text are known on each shard only.
#[test]
fn a_text_cannot_be_split() {
    let query = json!({"neural_sparse": {"f": {"query_text": "a", "analyzer": "standard"}}});
    assert_eq!(
        run(&json!({}), &json!({"query": query})),
        Err(
            "[neural_sparse_two_phase_processor] needs the [query_tokens] of a [neural_sparse] query, not a \
             [query_text]"
                .to_owned()
        )
    );
}
