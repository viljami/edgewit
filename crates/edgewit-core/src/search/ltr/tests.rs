//! The queries of learning to rank on a shard. Features score a constant, so what a model makes of them is worked out by
//! hand; the scores of words are compared with OpenSearch in the compat tests (`learning_to_rank.rs`).

use std::sync::Arc;

use rstest::{fixture, rstest};
use serde_json::{Value, json};
use tempfile::TempDir;

use super::stored::{Wanted, wanted};
use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    engine::Engine,
    error::ErrorKind,
    json_tree,
    search::{
        Filters, describe::describe, explain::explain, query, request, search,
        shape_query::indexed::FOUND,
    },
    shard::Change,
};

mod logs;
mod scripts;
mod words;

const TITLES: [&str; 4] = ["rambo", "rambo rocky rambo", "rocky", "none"];

/// An index with [`TITLES`], whose document `n` has the number `n`.
struct Films {
    engine: Engine,
    _data: TempDir,
}

#[fixture]
fn films() -> Films {
    let data = tempfile::tempdir().unwrap();
    let mappings = json!({"properties": {"title": {"type": "text"}, "n": {"type": "integer"}, "tag": {"type": "keyword"}}});
    let catalog = Arc::new(Catalog::open(data.path()).unwrap());
    let engine = Engine::new(catalog, data.path(), 15 << 20);
    engine.recover().unwrap();
    let body = json!({"settings": {"number_of_shards": 1}, "mappings": mappings}).to_string();
    let created = CreateBody::parse(body.as_bytes()).unwrap();
    let mut meta = IndexMeta::new("films").unwrap();
    (meta.settings, meta.mappings) = (created.settings, created.mappings);
    engine.create_index(&meta).unwrap();
    for (n, title) in TITLES.iter().enumerate() {
        let film = json!({"title": title, "n": n, "tag": title}).to_string();
        let (_, shard) = engine.index_for("films", &n.to_string()).unwrap();
        let written = shard.write(&n.to_string(), |_| Ok(Change::Index(film)));
        written.unwrap();
    }
    engine.refresh("films").unwrap();
    Films {
        engine,
        _data: data,
    }
}

impl Films {
    /// The hits for `body`, or the reason why a shard failed.
    fn hits(&self, body: &Value) -> Result<Vec<Value>, String> {
        let node = json_tree::parse(&body.to_string()).unwrap();
        let request = request::search(Some(&node), None, None).unwrap();
        match search(&self.engine.targets("films").unwrap(), &request) {
            Ok(found) => Ok(found.hits),
            Err(error) => {
                let cause = error.detail.and_then(|detail| detail.cause).unwrap();
                Err(cause.reason)
            }
        }
    }

    /// `id:score` for each hit of `query`.
    fn scores(&self, query: &Value) -> String {
        let hits = self.hits(&json!({"query": query}));
        let shown = |hit: &Value| {
            let id = hit["_id"].as_str().unwrap();
            format!("{id}:{}", hit["_score"])
        };
        hits.map_or_else(
            |why| format!("! {why}"),
            |hits| hits.iter().map(shown).collect::<Vec<_>>().join(" "),
        )
    }
}

/// A query that gives `score` to the films with a number from `from`.
fn from(from: i64, score: f64) -> Value {
    json!({"constant_score": {"filter": {"range": {"n": {"gte": from}}}, "boost": score}})
}

/// The set of the features `one`, which scores 2 from film 1, `two`, which scores a parameter from film 2, and `sum`,
/// which adds another parameter to twice `one`.
fn set() -> Value {
    let two =
        json!({"constant_score": {"filter": {"range": {"n": {"gte": 2}}}, "boost": "{{much}}"}});
    json!({"name": "s", "features": [
        {"name": "one", "params": [], "template_language": "mustache", "template": from(1, 2.0)},
        {"name": "two", "params": ["much"], "template_language": "mustache", "template": two},
        {"name": "sum", "params": ["more"], "template_language": "derived_expression", "template": "one * 2 + more"}
    ]})
}

/// What a store has of the model of `weights` over the set.
fn linear(weights: &Value) -> Value {
    let model = json!({"type": "model/linear", "definition": weights.to_string()});
    json!({"type": "model", "name": "m", "model": {"name": "m", "feature_set": set(), "model": model}})
}

/// An `sltr` query for which the store has `found`, with `more` parameters.
fn sltr(found: &Value, more: &Value) -> Value {
    let kind = found["type"].as_str().unwrap();
    let mut query = json!({kind: "x", "params": {"much": 3, "more": 0.5}, FOUND: found});
    let more = more.as_object().unwrap().clone();
    query.as_object_mut().unwrap().extend(more);
    json!({"sltr": query})
}

fn of_set() -> Value {
    json!({"type": "featureset", "name": "s", "featureset": set()})
}

#[rstest]
#[case::by_weight(json!({"one": 1, "two": 10}), json!({}), "2:32.0 3:32.0 1:2.0 0:0.0")]
#[case::derived(json!({"sum": 2}), json!({}), "1:9.0 2:9.0 3:9.0 0:1.0")]
#[case::boosted(json!({"one": 1.5}), json!({"boost": 2}), "1:6.0 2:6.0 3:6.0 0:0.0")]
#[case::some_active(
    json!({"one": 1, "two": 10}), json!({"active_features": ["two"]}), "2:30.0 3:30.0 0:0.0 1:0.0"
)]
#[case::one_active(json!({"one": 1, "two": 10}), json!({"active_features": "one"}), "1:2.0 2:2.0 3:2.0 0:0.0")]
fn a_model_scores_every_document(
    films: Films,
    #[case] weights: Value,
    #[case] more: Value,
    #[case] scores: &str,
) {
    assert_eq!(films.scores(&sltr(&linear(&weights), &more)), scores);
}

#[rstest]
fn a_set_scores_the_sum_of_its_features(films: Films) {
    let scores = films.scores(&sltr(&of_set(), &json!({})));
    assert_eq!(scores, "2:9.5 3:9.5 1:6.5 0:0.5");
}

#[rstest]
#[case::another_feature(
    json!({"active_features": ["one", "zz"]}), "Feature: [zz] provided in active_features does not exist"
)]
#[case::no_param(json!({"params": {"more": 1}}), "Missing required param(s): [much]")]
#[case::a_word(json!({"params": {"more": "x", "much": 1}}), "parameter: more expected to be of type Double")]
fn a_query_that_does_not_fit_the_set_fails_on_the_shard(
    films: Films,
    #[case] more: Value,
    #[case] why: &str,
) {
    let scores = films.scores(&sltr(&of_set(), &more));
    assert!(scores.contains(why), "{scores}");
}

#[rstest]
#[case::matching(3, 32.0, [("Feature 0(one):", 2.0), ("Feature 1(two):", 3.0), ("Feature 2(sum):", 4.5)])]
#[case::not_matching(0, 0.0, [
    ("Feature 0(one): [no match, default value of 0.00 used]", 0.0),
    ("Feature 1(two): [no match, default value of 0.00 used]", 0.0),
    ("Feature 2(sum):", 0.5),
])]
fn the_score_of_a_document_is_explained_by_the_features(
    films: Films,
    #[case] film: usize,
    #[case] score: f64,
    #[case] features: [(&str, f64); 3],
) {
    let query = sltr(&linear(&json!({"one": 1, "two": 10})), &json!({}));
    let query = query::parse(&json_tree::parse(&query.to_string()).unwrap()).unwrap();
    let (meta, shard) = films.engine.targets("films").unwrap().remove(0);
    let explained = explain(&meta, &shard, &query, &Filters::new(), &film.to_string());
    let (_, tree) = explained.unwrap().unwrap();
    assert_eq!(tree["value"], score, "{tree}");
    assert_eq!(tree["description"], " LtrModel: linear using features:");
    let shown = tree["details"].as_array().unwrap().iter();
    let shown: Vec<Value> = shown
        .map(|feature| json!([feature["description"], feature["value"]]))
        .collect();
    let expected: Vec<Value> = features.iter().map(|feature| json!(feature)).collect();
    assert_eq!(shown, expected);
}

#[rstest]
#[case::model(json!({"model": "m", "featureset": "s", "params": {}}), Some((".ltrstore", "model", "m")))]
#[case::set(
    json!({"featureset": "s", "store": "films", "params": {}, "cache": true, "_name": "q"}),
    Some((".ltrstore_films", "featureset", "s"))
)]
#[case::nothing(json!({"params": {}}), None)]
fn a_query_wants_an_element_of_a_store(
    #[case] body: Value,
    #[case] expected: Option<(&str, &'static str, &str)>,
) {
    let node = json_tree::parse(&body.to_string()).unwrap();
    let expected = expected.map(|(index, kind, name)| Wanted {
        index: index.to_owned(),
        kind,
        name: name.to_owned(),
    });
    assert_eq!(wanted(&node), expected);
}

#[rstest]
#[case::no_model(json!({"sltr": {"params": {}}}), "Either [model] or [featureset] must be set.")]
#[case::no_params(json!({"sltr": {"model": "m"}}), "Field [params] is mandatory.")]
#[case::params(json!({"sltr": {"params": 5}}), "[1:19] [sltr] params doesn't support values of type: VALUE_NUMBER")]
#[case::cache(json!({"sltr": {"cache": 5}}), "[1:18] [sltr] cache doesn't support values of type: VALUE_NUMBER")]
#[case::model(json!({"sltr": {"model": {}}}), "[1:18] [sltr] model doesn't support values of type: START_OBJECT")]
#[case::unknown(json!({"sltr": {"zork": 1}}), "[1:10] [sltr] unknown field [zork]")]
#[case::inline_without_model(json!({"ltr": {"features": []}}), "[ltr] query requires a model, none specified")]
#[case::inline_unknown(json!({"ltr": {"zork": 1}}), "[1:9] [ltr] unknown field [zork]")]
#[case::inline_features(
    json!({"ltr": {"features": 1}}), "[1:20] [ltr] features doesn't support values of type: VALUE_NUMBER"
)]
#[case::inline_language(
    json!({"ltr": {"model": {"lang": "zork", "source": ""}}}), "script_lang not supported [zork]"
)]
#[case::inline_params(
    json!({"ltr": {"model": {"params": {"a": 1}}}}), "[1:18] [script] unknown field [params]"
)]
#[case::explorer_without_query(json!({"match_explorer": {"type": "sum_raw_tf"}}), "Field [query] is mandatory.")]
#[case::explorer_without_type(json!({"match_explorer": {"query": {"match_all": {}}}}), "Field [type] is mandatory.")]
#[case::explorer_query(
    json!({"match_explorer": {"query": 1}}), "[1:28] [match_explorer] query doesn't support values of type: VALUE_NUMBER"
)]
#[case::explorer_unknown(json!({"match_explorer": {"zork": 1}}), "[1:20] [match_explorer] unknown field [zork]")]
#[case::words_without_expression(json!({"term_stat": {"terms": ["a"]}}), "Field [expr] is mandatory")]
#[case::words_without_words(json!({"term_stat": {"expr": "df"}}), "Field [terms] is mandatory")]
#[case::words_unknown(json!({"term_stat": {"zork": 1}}), "[1:15] [term_stat] unknown field [zork]")]
#[case::a_word_that_is_an_object(
    json!({"term_stat": {"terms": [{}]}}), "[1:23] [term_stat] terms doesn't support values of type: START_ARRAY"
)]
fn a_query_that_is_not_complete_is_refused(#[case] query: Value, #[case] reason: &str) {
    let node = json_tree::parse(&query.to_string()).unwrap();
    assert_eq!(query::parse(&node).unwrap_err().reason, reason);
}

#[rstest]
#[case::weights("## Coordinate Ascent\n1:2 2:0.5", "2:5.5 3:5.5 1:4.0 0:0.0")]
#[case::another_kind("## Zork", "! failed to create query: ")]
fn a_model_in_the_request_scores_its_features(
    films: Films,
    #[case] model: &str,
    #[case] expected: &str,
    #[values(true, false)] as_script: bool,
) {
    let model = if as_script {
        json!({"source": model, "lang": "ranklib", "params": {}})
    } else {
        json!(model)
    };
    let query = json!({"ltr": {"model": model, "features": [from(1, 2.0), from(2, 3.0)]}});
    let scores = films.scores(&query);
    assert!(scores.starts_with(expected), "{scores}");
}

#[rstest]
#[case::one(from(1, 2.0), "1:4.0 2:4.0 3:4.0 0:0.0")]
#[case::none(json!([]), "0:1.0 1:1.0 2:1.0 3:1.0")]
fn a_model_in_the_request_may_have_one_feature_or_none(
    films: Films,
    #[case] features: Value,
    #[case] expected: &str,
) {
    let query = json!({"ltr": {"model": "## Coordinate Ascent\n1:2", "features": features}});
    assert_eq!(films.scores(&query), expected);
}

#[rstest]
#[case::ranked(sltr(&of_set(), &json!({})), "rankerquery:")]
#[case::explorer(json!({"match_explorer": {"type": "sum_raw_tf", "query": {"match": {"title": "Rambo"}}}}), "title:rambo")]
#[case::words(json!({"term_stat": {"expr": "df", "terms": ["a"]}}), "null")]
fn a_query_is_shown_as_lucene_does(films: Films, #[case] query: Value, #[case] expected: &str) {
    let node = json_tree::parse(&query.to_string()).unwrap();
    let (meta, _) = films.engine.targets("films").unwrap().remove(0);
    assert_eq!(
        describe(&query::parse(&node).unwrap(), &meta.mappings),
        expected
    );
}

#[test]
fn a_query_that_the_server_did_not_look_up_is_refused() {
    let query = json!({"sltr": {"model": "m", "params": {}}}).to_string();
    let refused = query::parse(&json_tree::parse(&query).unwrap()).unwrap_err();
    assert_eq!(
        refused.kind,
        ErrorKind::IllegalArgumentException,
        "{refused:?}"
    );
}
