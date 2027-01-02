//! What a script makes of the body of a search. `search_pipeline_scripts.rs` of the compat tests has whole searches.

use rstest::rstest;
use serde_json::{Value as Json, json};

use crate::{
    error::IndexError,
    search_pipeline::{Context, Pipeline, State, Watch},
};

/// `search` after the request processors `before` and then `script`, and what they keep.
fn after(before: &[Json], script: &str, search: Json) -> (Json, State, Result<(), IndexError>) {
    let script = json!({"script": {"source": script}});
    let processors: Vec<&Json> = before.iter().chain([&script]).collect();
    let pipeline = json!({"request_processors": processors});
    let pipeline = Pipeline::parse("p", &pipeline, None).unwrap();
    let Json::Object(mut search) = search else {
        panic!("a search is an object");
    };
    let mut state = State::default();
    let ran = pipeline.before(&mut search, &mut state, 0);
    (Json::Object(search), state, ran.map(|_| ()))
}

#[rstest]
#[case::nothing("return;", json!({"query": {"match_all": {}}}), json!({"query": {"match_all": {}}}))]
#[case::more("ctx._source.size += 2", json!({"size": 3}), json!({"size": 5}))]
#[case::no_size_is_less_than_0("ctx._source.size += 2", json!({}), json!({"size": 1}))]
#[case::texts("ctx._source.size *= 2", json!({"size": "3"}), json!({"size": 6}))]
#[case::fractions("ctx._source.size *= 2", json!({"size": 3.9}), json!({"size": 6}))]
#[case::flags("ctx._source.explain = !ctx._source.profile", json!({"profile": "true"}), json!({"explain": false, "profile": "true"}))]
#[case::a_flag_is_taken_away("ctx._source.version = null", json!({"version": true}), json!({}))]
#[case::all_hits("ctx._source.track_total_hits = 2147483647", json!({}), json!({"track_total_hits": true}))]
#[case::no_hits("ctx._source.track_total_hits = -1", json!({"track_total_hits": 5}), json!({"track_total_hits": false}))]
#[case::some_hits("ctx._source.track_total_hits = 7", json!({}), json!({"track_total_hits": 7}))]
#[case::reads_all_hits("ctx._source.size = ctx._source.track_total_hits == 2147483647 ? 1 : 2", json!({"track_total_hits": true}), json!({"size": 1, "track_total_hits": true}))]
#[case::reads_no_hits("ctx._source.size = ctx._source.track_total_hits == -1 ? 1 : 2", json!({"track_total_hits": false}), json!({"size": 1, "track_total_hits": false}))]
#[case::never_early("ctx._source.terminate_after = 0", json!({"terminate_after": 5}), json!({}))]
#[case::least_score("ctx._source.min_score *= 2", json!({"min_score": 0.5}), json!({"min_score": 1.0}))]
fn a_script_sets_options_of_a_search(
    #[case] script: &str,
    #[case] search: Json,
    #[case] expected: Json,
) {
    let (search, _, ran) = after(&[], script, search);
    assert_eq!(ran.map_err(|error| error.reason), Ok(()));
    assert_eq!(search, expected);
}

#[rstest]
#[case::there("ctx._source.getByPath('size')", "7")]
#[case::nothing("ctx._source.getByPath('size', 3) == null", "false")]
#[case::deeper(
    "ctx._source.getByPath('size.a', 3)",
    "Non-container [java.lang.Integer] at [a], index [1] in path [size.a]"
)]
#[case::kept("ctx.request_context.getByPath('a', 3)", "3")]
fn a_script_reads_an_option_by_its_path(#[case] script: &str, #[case] expected: &str) {
    let script = format!("throw new Exception('' + ({script}))");
    let (_, _, ran) = after(&[], &script, json!({"size": 7}));
    let error = ran.unwrap_err();
    let cause = error.detail.and_then(|detail| detail.caused_by).unwrap();
    assert_eq!(cause.reason, expected);
}

#[rstest]
fn a_least_score_that_json_does_not_have_is_one_that_no_document_reaches(
    #[values("NaN", "POSITIVE_INFINITY")] least: &str,
) {
    let script = format!("ctx._source.min_score = Float.{least}");
    let (search, ..) = after(&[], &script, json!({}));
    assert_eq!(search["min_score"], json!(f64::MAX));
}

#[test]
fn what_a_script_did_before_it_failed_stays() {
    let script = "ctx._source.size = 1; ctx.request_context.a = 2; ctx._source.query = null";
    let (search, state, ran) = after(&[], script, json!({"size": 5}));
    assert!(ran.is_err());
    assert_eq!(search, json!({"size": 1}));
    assert!(state.kept.contains_key("a"));
}

/// How many of three hits are left, or the kind and the reason of the refusal.
fn cut(script: &str) -> Result<usize, (String, String)> {
    let more = json!({"oversample": {"sample_factor": 2}});
    let (search, state, ran) = after(&[more], script, json!({"size": 2}));
    assert_eq!(ran.map_err(|error| error.reason), Ok(()));
    let truncate = json!({"response_processors": [{"truncate_hits": {}}]});
    let truncate = Pipeline::parse("p", &truncate, None).unwrap();
    let mut answer = json!({"hits": {"hits": [{}, {}, {}]}});
    let mut context = Context {
        state: &state,
        search: search.as_object().unwrap(),
        models: &mut crate::ingest::models::Models::default(),
        used: &mut Vec::new(),
        watch: &mut Watch::default(),
    };
    let ran = truncate.after(&mut answer, &mut context, 0);
    ran.map_err(|error| (error.kind.as_str().to_owned(), error.reason.clone()))?;
    Ok(answer["hits"]["hits"].as_array().unwrap().len())
}

#[rstest]
#[case::as_it_was("return;", 2)]
#[case::changed("ctx.request_context.original_size -= 1", 1)]
#[case::kept_as_another("ctx.request_context.a = [1, 'x', ['b': 2.5]]", 2)]
fn a_later_processor_sees_what_a_script_keeps(#[case] script: &str, #[case] expected: usize) {
    assert_eq!(cut(script), Ok(expected));
}

#[rstest]
#[case::long(
    "ctx.request_context.original_size = 2L",
    "class_cast_exception",
    "class java.lang.Long cannot be cast to class java.lang.Integer (java.lang.Long and java.lang.Integer are in module java.base of loader 'bootstrap')"
)]
#[case::negative(
    "ctx.request_context.original_size = -1",
    "negative_array_size_exception",
    "-1"
)]
#[case::nothing(
    "ctx.request_context.original_size = null",
    "illegal_state_exception",
    "Must specify target_size unless an earlier processor set original_size"
)]
fn a_size_that_is_none_is_refused(#[case] script: &str, #[case] kind: &str, #[case] why: &str) {
    assert_eq!(cut(script), Err((kind.to_owned(), why.to_owned())));
}

#[test]
fn a_value_that_cannot_be_kept_is_refused() {
    let script = "ctx.request_context.a = new StringBuilder()";
    let (_, _, ran) = after(&[], script, json!({}));
    let expected =
        "Edgewit cannot keep a [java.lang.StringBuilder] in the request_context, under [a]";
    assert_eq!(ran.unwrap_err().reason, expected);
}

#[rstest]
#[case::kept("a", 1)]
#[case::kept_as_null("b", 0)]
#[case::never_kept("c", 0)]
fn a_script_asks_whether_something_is_kept(#[case] key: &str, #[case] size: i64) {
    let script = format!(
        "def kept = ctx.request_context; kept.a = 2; kept.b = null; \
         ctx._source.size = kept.containsKey('{key}') ? 1 : 0"
    );
    let (search, _, ran) = after(&[], &script, json!({}));
    assert_eq!(ran.map_err(|error| error.reason), Ok(()));
    assert_eq!(search["size"], size);
}
