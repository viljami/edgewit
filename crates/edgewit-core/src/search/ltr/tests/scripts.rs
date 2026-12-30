//! Features that are scripts. What they give is what OpenSearch 3.10.1 with the plugin gives.

use edgewit_ltr::element::Element;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Films, films, from, sltr};
use crate::search::ltr::{logging::NAME, logging::SHOWN, stored};

/// The set of `one`, which scores 2 from film 1, of the script `f` with `params`, and of `last`, which scores 3 from film 2.
/// The script takes `asked` of the parameters of a search.
fn set(source: &str, params: &Value, asked: &[&str]) -> Value {
    let query = |name: &str, query: Value| json!({"name": name, "params": [], "template_language": "mustache", "template": query});
    let script = json!({"lang": "painless", "source": source, "params": params});
    json!({"type": "featureset", "name": "s", "featureset": {"name": "s", "features": [
        query("one", from(1, 2.0)),
        {"name": "f", "params": asked, "template_language": "script_feature", "template": script},
        query("last", from(2, 3.0)),
    ]}})
}

/// What the script alone scores in each film, in order, or why it fails.
fn scored(films: &Films, set: &Value, given: &Value) -> Result<Vec<Value>, String> {
    let named = json!({"_name": "q", "params": given});
    let body = json!({
        "query": {"bool": {"filter": sltr(set, &named)}}, "sort": "n",
        "ext": {NAME: {"log_specs": {"name": "l", "named_query": "q"}}},
    });
    let hits = films.hits(&body)?;
    let of = |hit: &Value| hit["fields"][SHOWN][0]["l"][1]["value"].clone();
    Ok(hits.iter().map(of).collect())
}

#[rstest]
#[case::the_document("doc['n'].value + 1", [1.0, 2.0, 3.0, 4.0])]
#[case::a_feature_before("params.feature_vector.one * 2", [0.0, 4.0, 4.0, 4.0])]
#[case::itself("params.feature_vector.f + 1", [1.0; 4])]
#[case::a_feature_after("params.feature_vector['last'] + 1", [1.0; 4])]
#[case::no_feature("params.feature_vector.get('zz') == null ? 1 : 2", [1.0; 4])]
#[case::all_features("double s = params.feature_vector.size(); for (e in params.feature_vector.entrySet()) { s += e.value } s", [3.0, 5.0, 5.0, 5.0])]
#[case::no_score("_score", [0.0; 4])]
#[case::no_words("params.termStats == null && params.matchCount == null ? 1 : 2", [1.0; 4])]
fn a_script_scores_every_document(films: Films, #[case] source: &str, #[case] expected: [f64; 4]) {
    let scores = scored(&films, &set(source, &json!({}), &[]), &json!({}));
    assert_eq!(scores, Ok(expected.map(Value::from).to_vec()));
}

#[rstest]
#[case::its_own("params.c", json!({"c": 7}), &[], 7.0)]
#[case::of_the_search("params.a", json!({}), &["a"], 5.0)]
#[case::of_the_search_first("params.a", json!({"a": 1}), &["a"], 5.0)]
#[case::with_another_name("params.a == null ? params.b : 0", json!({"extra_script_params": {"a": "b"}}), &["a"], 5.0)]
#[case::not_asked_for("params.a == null ? 1 : 2", json!({}), &[], 1.0)]
fn a_script_has_params(
    films: Films,
    #[case] source: &str,
    #[case] params: Value,
    #[case] asked: &[&str],
    #[case] expected: f64,
) {
    let scores = scored(&films, &set(source, &params, asked), &json!({"a": 5}));
    assert_eq!(scores, Ok(vec![json!(expected); 4]));
}

/// The titles are "rambo", "rambo rocky rambo", "rocky" and "none".
#[rstest]
#[case::met("params.matchCount.get()", [1.0, 2.0, 1.0, 0.0])]
#[case::different("params.uniqueTerms", [2.0; 4])]
#[case::documents("params.termStats.get().df[0]", [2.0; 4])]
#[case::often("params.termStats.get().ttf[0]", [3.0; 4])]
#[case::rare("Math.round(params.termStats.get().idf[1] * 100)", [151.0; 4])]
#[case::times("params.termStats.get().tf[0]", [1.0, 2.0, 0.0, 0.0])]
#[case::places("params.termStats.get().tp[0]", [1.0, 2.0, 0.0, 0.0])]
#[case::kinds("params.termStats.get().size()", [5.0; 4])]
fn a_script_gets_the_numbers_of_words(
    films: Films,
    #[case] source: &str,
    #[case] expected: [f64; 4],
    #[values(
        json!({"fields": ["title"], "terms": ["rambo Rocky"]}),
        json!({"fields": "f", "terms": "t", "analyzer": "!standard"}),
        json!({"fields": "f", "terms": "t", "analyzer": "a"}),
        json!({"fields": "f", "terms": "t", "analyzer": "unknown"})
    )]
    words: Value,
) {
    let given = json!({"f": ["title"], "t": ["Rambo", "rocky rambo"], "a": "simple"});
    let set = set(source, &json!({"term_stat": words}), &[]);
    let expected = expected.map(Value::from).to_vec();
    assert_eq!(scored(&films, &set, &given), Ok(expected));
}

const NO_TYPE: &str = "Cannot invoke \"org.opensearch.index.mapper.MappedFieldType.getTextSearchInfo()\" because \"fieldType\" is null";
const NO_MAP: &str = "class java.lang.Integer cannot be cast to class java.util.HashMap (java.lang.Integer and java.util.HashMap are in module java.base of loader 'bootstrap')";

#[rstest]
#[case::no_fields(json!({"terms": ["a"]}), "Term Stats injection requires fields and terms")]
#[case::no_words(json!({"fields": ["title"]}), "Term Stats injection requires fields and terms")]
#[case::no_param(json!({"fields": ["title"], "terms": "zz"}), "Term Stats injection requires fields and terms")]
#[case::no_analyzer(json!({"fields": ["title"], "terms": ["a"], "analyzer": "!zz"}), "No analyzer found for [zz]")]
#[case::no_field(json!({"fields": ["zz"], "terms": ["a"]}), NO_TYPE)]
#[case::no_object(json!(5), NO_MAP)]
fn words_that_cannot_be_looked_up_are_refused(
    films: Films,
    #[case] words: Value,
    #[case] why: &str,
) {
    let set = set("1.0", &json!({"term_stat": words}), &[]);
    let expected = format!("failed to create query: {why}");
    assert_eq!(scored(&films, &set, &json!({})), Err(expected));
}

#[rstest]
#[case::below_0(
    "-1.0",
    "script score function must not produce negative scores, but got: [-1.0]"
)]
#[case::thrown("throw new Exception('x')", "runtime error")]
#[case::unread(")", "failed to create query: compile error")]
#[case::no_number("'a'", "failed to create query: compile error")]
#[case::log("params.extra_logging.zz", "runtime error")]
#[case::changed("params.feature_vector.one = 3; 1", "runtime error")]
fn a_script_that_fails_fails_the_search(films: Films, #[case] source: &str, #[case] why: &str) {
    let set = set(source, &json!({}), &[]);
    let search = films.scores(&sltr(&set, &json!({})));
    assert_eq!(search, format!("! {why}"));
    assert_eq!(scored(&films, &set, &json!({})), Err(why.to_owned()));
}

#[rstest]
fn a_parameter_of_a_script_has_to_be_there(films: Films) {
    let set = set("params.a", &json!({}), &["a"]);
    let why = "failed to create query: Missing required param(s): [a]";
    assert_eq!(scored(&films, &set, &json!({})), Err(why.to_owned()));
}

#[rstest]
fn a_score_that_is_no_number_is_logged(films: Films) {
    let scores = scored(&films, &set("Double.NaN", &json!({}), &[]), &json!({}));
    assert_eq!(scores, Ok(vec![json!("NaN"); 4]));
}

/// As with every score that is no number: it is no hit when hits come by their scores, and counts.
#[rstest]
fn a_score_that_is_no_number_is_no_hit(films: Films) {
    let set = set("doc['n'].value == 1 ? Double.NaN : 1", &json!({}), &[]);
    assert_eq!(films.scores(&sltr(&set, &json!({}))), "2:6.0 3:6.0 0:1.0");
}

#[rstest]
#[case::nothing("1.0", None)]
#[case::asked("params.extra_logging.get(); 1", Some(json!({})))]
#[case::kept("def l = params.extra_logging.get(); if (l != null) { l.n = doc['n'].value; l.put('l', [1, 'a']) } 1", Some(json!({"n": 3, "l": [1, "a"]})))]
fn a_script_logs_more_than_its_score(
    films: Films,
    #[case] source: &str,
    #[case] more: Option<Value>,
) {
    let named = json!({"_name": "q"});
    let body = json!({
        "query": sltr(&set(source, &json!({}), &[]), &named),
        "ext": {NAME: {"log_specs": {"name": "l", "named_query": "q"}}},
    });
    let hits = films.hits(&body).unwrap();
    let last = hits.iter().find(|hit| hit["_id"] == "3").unwrap();
    let logged = last["fields"][SHOWN][0]["l"].as_array().unwrap();
    let shown = more.map(|more| json!({"name": "extra_logging", "value": more}));
    assert_eq!(logged.get(3), shown.as_ref());
}

#[rstest]
#[case::text(json!("1.0"), "[1:1] [script] Expected START_OBJECT but was: VALUE_NUMBER")]
#[case::unknown(json!({"source": "1.0", "zz": 1}), "[1:17] [script] unknown field [zz]")]
#[case::nothing(
    json!({"lang": "painless"}), "must specify either [source] for an inline script or [id] for a stored script"
)]
#[case::names(
    json!({"source": "1", "params": {"extra_script_params": 5}}),
    "class java.lang.Integer cannot be cast to class java.util.Map (java.lang.Integer and java.util.Map are in module java.base of loader 'bootstrap')"
)]
fn a_template_that_is_no_script_is_not_kept(#[case] template: Value, #[case] why: &str) {
    let feature = json!({"name": "f", "template_language": "script_feature", "template": template});
    let feature = json!({"type": "feature", "name": "f", "feature": feature});
    let element = Element::stored(&feature, "feature").unwrap();
    assert_eq!(stored::check(&element).unwrap_err().reason, why);
}

#[test]
fn a_script_is_read_when_it_runs() {
    let template = json!({"source": ")"});
    let feature = json!({"name": "f", "template_language": "script_feature", "template": template});
    let feature = json!({"type": "feature", "name": "f", "feature": feature});
    let element = Element::stored(&feature, "feature").unwrap();
    assert!(stored::check(&element).is_ok());
}

#[rstest]
#[case::no_language(json!({"source": "1"}), "failed to create query: script_lang not supported [native]")]
#[case::another(json!({"source": "1", "lang": "zz"}), "failed to create query: script_lang not supported [zz]")]
#[case::stored(json!({"id": "nope"}), "failed to create query: unable to find script [nope] in cluster state")]
fn a_script_that_is_not_there_fails(films: Films, #[case] template: Value, #[case] why: &str) {
    let mut set = set("1", &json!({}), &[]);
    set["featureset"]["features"][1]["template"] = template;
    assert_eq!(films.scores(&sltr(&set, &json!({}))), format!("! {why}"));
}
