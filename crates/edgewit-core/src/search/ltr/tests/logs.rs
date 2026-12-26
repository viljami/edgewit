//! `ltr_log`: the scores of the features of each hit.

use rstest::rstest;
use serde_json::{Value, json};

use super::{Films, films, of_set, sltr};
use crate::{
    json_tree,
    search::ltr::logging::{NAME, SHOWN, parse},
};

/// The logs of the films 1 and 2 for `specs`: of a query with a name, of a rescorer, or of both.
fn logged(films: &Films, specs: &Value) -> Result<Vec<Value>, String> {
    let query = json!({"bool": {
        "filter": [{"terms": {"n": [1, 2]}}, sltr(&of_set(), &json!({"_name": "q"}))],
        "should": [{"match_all": {"_name": "all"}}]
    }});
    let rescore = |query: &Value| json!({"window_size": 10, "query": {"rescore_query": query}});
    let body = json!({
        "query": query, "ext": {NAME: {"log_specs": specs}}, "sort": ["n"],
    });
    let mut body = body;
    if specs.to_string().contains("rescore_index") {
        body["rescore"] = json!([
            rescore(&json!({"match_all": {}})),
            rescore(&sltr(&of_set(), &json!({})))
        ]);
        body.as_object_mut().unwrap().remove("sort");
    }
    let mut hits = films.hits(&body)?;
    hits.sort_by_key(|hit| hit["_id"].to_string());
    Ok(hits
        .iter()
        .map(|hit| hit["fields"][SHOWN][0].clone())
        .collect())
}

#[rstest]
#[case::named(json!({"named_query": "q"}), "q", json!({"name": "two"}))]
#[case::another_name(json!([{"name": "log", "named_query": "q"}]), "log", json!({"name": "two"}))]
#[case::zero(
    json!({"named_query": "q", "missing_as_zero": true}), "q", json!({"name": "two", "value": 0.0})
)]
#[case::rescore(json!({"rescore_index": 1}), "rescore[1]", json!({"name": "two"}))]
fn a_hit_shows_the_scores_of_the_features(
    films: Films,
    #[case] specs: Value,
    #[case] name: &str,
    #[case] missing: Value,
) {
    let one = json!({"name": "one", "value": 2.0});
    let two = json!({"name": "two", "value": 3.0});
    let sum = json!({"name": "sum", "value": 4.5});
    let expected = [
        json!({name: [one, missing, sum]}),
        json!({name: [one, two, sum]}),
    ];
    assert_eq!(logged(&films, &specs), Ok(expected.to_vec()));
}

#[rstest]
#[case::no_query(json!({"named_query": "zork"}), "No query named [zork] found")]
#[case::another_query(
    json!({"named_query": "all"}), "Query named [all] must be a [sltr] query [ApproximateScoreQuery] found"
)]
#[case::too_far(
    json!({"rescore_index": 2}), "rescore index [2] is out of bounds, only [2] rescore context(s) are available"
)]
#[case::another_rescorer(
    json!({"rescore_index": 0}), "Expected a [sltr] query but found a [ApproximateScoreQuery] at index [0]"
)]
fn a_log_of_another_query_fails(films: Films, #[case] specs: Value, #[case] why: &str) {
    let refused = logged(&films, &specs).unwrap_err();
    assert!(refused.contains(why), "{refused}");
}

#[rstest]
#[case::nothing(json!({}), "[ltr_log] should define at least one [log_specs]")]
#[case::empty(json!({"log_specs": []}), "[ltr_log] should define at least one [log_specs]")]
#[case::unknown(json!({"zork": 1}), "[1:2] [ltr_log] unknown field [zork]")]
#[case::specs(json!({"log_specs": 1}), "[1:14] [ltr_log] log_specs doesn't support values of type: VALUE_NUMBER")]
#[case::of_nothing(json!({"log_specs": {"name": "a"}}), "Either [named_query] or [rescore_index] must be set.")]
#[case::negative(
    json!({"log_specs": {"rescore_index": -1}}), "[rescore_index] must be a non-negative integer."
)]
#[case::index(
    json!({"log_specs": {"rescore_index": true}}),
    "[1:31] [spec] rescore_index doesn't support values of type: VALUE_BOOLEAN"
)]
#[case::zero(
    json!({"log_specs": {"missing_as_zero": 1}}),
    "[1:33] [spec] missing_as_zero doesn't support values of type: VALUE_NUMBER"
)]
#[case::unknown_in_spec(json!({"log_specs": {"zork": 1}}), "[1:15] [spec] unknown field [zork]")]
fn a_log_that_is_not_complete_is_refused(#[case] log: Value, #[case] reason: &str) {
    let node = json_tree::parse(&log.to_string()).unwrap();
    assert_eq!(parse(&node).unwrap_err().reason, reason);
}
