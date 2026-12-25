//! Starts of words after words that the analyzer takes out or adds, and the parameters on whole values. The scores are
//! those of OpenSearch 3.10.1.

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, TEXTS, open, scored};
use crate::create_body::CreateBody;

/// `stopped` and `stopped_docs` leave stop words out, and queries on `same` take `quick` and `brown` for one word.
#[fixture]
fn items() -> Items {
    let body = json!({
        "settings": {"analysis": {
            "filter": {"same": {"type": "synonym", "synonyms": ["quick, brown"]}},
            "analyzer": {"same": {"type": "custom", "tokenizer": "standard", "filter": ["lowercase", "same"]}},
        }},
        "mappings": {"properties": {
            "stopped": {"type": "text", "analyzer": "stop", "index_prefixes": {}},
            "stopped_docs": {"type": "text", "analyzer": "stop", "index_options": "docs"},
            "starts": {"type": "text", "index_prefixes": {}},
            "docs": {"type": "text", "index_options": "docs"},
            "same": {"type": "text", "index_prefixes": {}, "search_analyzer": "same"},
            "k": {"type": "keyword", "boost": 2},
            "ks": {"type": "keyword", "similarity": "boolean"},
            "at": {"type": "date", "boost": 2},
            "flag2": {"type": "boolean", "boost": 2},
        }},
    });
    let created = CreateBody::parse(body.to_string().as_bytes()).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    (meta.settings, meta.mappings) = (created.settings, created.mappings);
    engine.create_index(&meta).unwrap();
    let items = Items { dir, engine };
    for (id, text) in TEXTS.iter().enumerate() {
        let word = if id < 2 { "fox" } else { "dog" };
        items.put(
            &id.to_string(),
            &json!({
                "stopped": text, "stopped_docs": text, "starts": text, "docs": text, "same": text,
                "k": word, "ks": word, "at": format!("2020-01-0{}", id + 1), "flag2": id < 3,
            }),
        );
    }
    items.engine.refresh("items").unwrap();
    items
}

#[rstest]
#[case::missing_first(json!({"match_phrase_prefix": {"stopped": "the quick fo"}}), &["0:0.417", "5:0.346"])]
#[case::missing_between(json!({"match_phrase_prefix": {"stopped": "fox and the qu"}}), &["2:0.319"])]
#[case::missing_in_the_middle(json!({"match_phrase_prefix": {"stopped": "fox and the quick br"}}), &["2:0.799"])]
#[case::missing_nowhere(json!({"match_phrase_prefix": {"stopped": "quick do"}}), &[])]
#[case::alone_after_a_missing_one(json!({"match_phrase_prefix": {"stopped": "the do"}}), &["4:0.619", "1:0.511", "2:0.511"])]
#[case::loose(json!({"match_phrase_prefix": {"starts": {"query": "brown do", "slop": 3}}}), &["1:2.788", "2:0.640"])]
#[case::too_short(json!({"match_phrase_prefix": {"starts": "quick f"}}), &["5:0.652", "0:0.540", "6:0.253"])]
#[case::synonyms(json!({"match_phrase_prefix": {"same": "brown fo"}}), &["5:1.450", "0:1.200", "2:0.745", "6:0.562"])]
#[case::synonyms_as_starts(json!({"match_phrase_prefix": {"same": "fox quick"}}), &["5:1.104"])]
#[case::without_places(json!({"match_phrase_prefix": {"stopped_docs": "do"}}), &["4:1.883", "1:0.346", "2:0.310"])]
#[case::lenient(json!({"multi_match": {"query": "quick fox", "type": "phrase", "fields": ["docs"], "lenient": true}}), &[])]
#[case::keyword(json!({"term": {"k": "fox"}}), &["0:2.000", "1:2.000"])]
#[case::date(json!({"term": {"at": "2020-01-02"}}), &["1:2.000"])]
#[case::flag(json!({"term": {"flag2": true}}), &["0:0.752", "1:0.752", "2:0.752"])]
#[case::constant_fuzzy(json!({"fuzzy": {"ks": "fix"}}), &["0:0.667", "1:0.667"])]
#[case::fuzzy(json!({"fuzzy": {"k": "fix"}}), &["0:0.352", "1:0.352"])]
#[case::no_flag(json!({"range": {"flag2": {"gt": true}}}), &[])]
fn scores(items: Items, #[case] query: Value, #[case] expected: &[&str]) {
    assert_eq!(scored(&items, &query), expected);
}

/// The start of a word after a missing one is a phrase, and one on whole values no number.
#[rstest]
#[case::start(json!({"query": {"match_phrase_prefix": {"stopped_docs": "the do"}}}), "failed to create query: field:[stopped_docs] was indexed without position data; cannot run PhraseQuery")]
#[case::weight(json!({"aggs": {"a": {"weighted_avg": {"value": {"field": "n"}, "weight": {"field": "ks"}}}}}), "Expected numeric type on field [ks], but got [keyword]")]
#[case::format(json!({"aggs": {"a": {"terms": {"field": "ks", "format": "0.0"}}}}), "Field [ks] of type [keyword] does not support custom formats")]
#[case::factor(json!({"query": {"function_score": {"field_value_factor": {"field": "ks"}}}}), "failed to create query: field [ks] of type [keyword] holds no numbers")]
#[case::words(json!({"aggs": {"a": {"terms": {"field": "docs"}}}}), "Text fields are not optimised for operations that require per-document field data like aggregations and sorting, so these operations are disabled by default. Please use a keyword field instead. Alternatively, set fielddata=true on [docs] in order to load field data by uninverting the inverted index. Note that this can use significant memory.")]
fn refused(items: Items, #[case] body: Value, #[case] reason: &str) {
    let error = items.search(&body).unwrap_err();
    assert_eq!(error.detail.unwrap().cause.unwrap().reason, reason);
}

/// The format of a mean of dates is one for numbers; other dates have one of their own.
#[rstest]
#[case::dates(json!({"max": {"field": "at", "format": "yyyy"}}), json!({"value": 1_578_355_200_000.0, "value_as_string": "2020"}))]
#[case::mean(json!({"weighted_avg": {"value": {"field": "at"}, "weight": {"field": "flag2"}, "format": "0.0"}}), json!({"value": 1_577_923_200_000.0, "value_as_string": "1577923200000.0"}))]
fn formats(items: Items, #[case] agg: Value, #[case] expected: Value) {
    let found = items.search(&json!({"aggs": {"a": agg}})).unwrap();
    let found = serde_json::to_value(found.aggregations).unwrap();
    assert_eq!(found["a"], expected);
}

/// A histogram of dates reads its format on a field that no index has too; `terms` does not.
#[rstest]
#[case::dates(json!({"max": {"field": "at", "format": "foo"}}), true)]
#[case::histogram(json!({"date_histogram": {"field": "none", "calendar_interval": "day", "format": "foo"}}), true)]
#[case::fitted_histogram(json!({"auto_date_histogram": {"field": "none", "format": "foo"}}), true)]
#[case::ranges(json!({"date_range": {"field": "none", "format": "foo", "ranges": [{"to": "now"}]}}), true)]
#[case::terms(json!({"terms": {"field": "none", "format": "foo"}}), false)]
fn formats_without_a_date(items: Items, #[case] agg: Value, #[case] refused: bool) {
    let found = items.search(&json!({"aggs": {"a": agg}}));
    let reason = found
        .err()
        .map(|error| error.detail.unwrap().cause.unwrap().reason);
    let expected = refused.then_some("Invalid format: [foo]: Unknown pattern letter: f");
    assert_eq!(reason.as_deref(), expected);
}
