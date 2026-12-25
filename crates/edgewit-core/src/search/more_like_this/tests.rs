//! What `more_like_this` finds: `tests/found.json` has queries made at random, with the scores that OpenSearch 3.10.1 gave.
//! Documents of an index, which the server reads, are in the compat tests (`more_like_this.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::items::found;
use crate::search::tests::recorded::{Recorded, Texts, check_refused};

fn recorded() -> Recorded<Value> {
    serde_json::from_str(include_str!("tests/found.json")).unwrap()
}

#[fixture]
fn texts() -> Texts {
    let properties = json!({
        "t": {"type": "text", "fields": {"k": {"type": "keyword"}}}, "u": {"type": "text"},
        "e": {"type": "text", "analyzer": "english"}, "v": {"type": "text", "term_vector": "with_positions"},
        "k": {"type": "keyword"}, "m": {"type": "match_only_text"}, "al": {"type": "alias", "path": "t"},
        "i": {"type": "integer"}, "o": {"type": "nested", "properties": {"t": {"type": "text"}}},
    });
    let texts = Texts::new(&json!({"mappings": {"properties": properties}}), &[], &[]);
    for (id, document) in recorded().texts.iter().enumerate() {
        texts.write(&id.to_string(), document);
    }
    texts
}

#[rstest]
fn queries_find_what_opensearch_finds(texts: Texts) {
    for answer in recorded().answers {
        let query = answer.query.clone();
        assert_eq!(texts.found(&query), answer.rounded(), "{query}");
    }
}

/// `more_like_this` for `like` in `t`, with the parameters of `more` and no least for a word.
fn asked(like: &Value, more: &Value) -> Value {
    let mut all = json!({"like": like, "fields": ["t"], "min_term_freq": 1, "min_doc_freq": 1});
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    json!({ "more_like_this": all })
}

/// Scores that OpenSearch 3.10.1 gave.
#[rstest]
#[case::keyword(json!({"doc": {"k": "me"}}), json!({"fields": ["k"]}), "0:1.22072")]
#[case::keyword_boosted(json!({"doc": {"k": "me"}}), json!({"fields": ["k"], "boost": 2}), "0:2.44143")]
#[case::text_for_a_keyword(json!("me"), json!({"fields": ["k"]}), "0:1.22072")]
#[case::two_words_at_least(json!("ba da"), json!({"fields": ["t"], "minimum_should_match": "2"}), "0:1.01576 5:1.26356")]
#[case::fewer_words_than_asked_for(json!("ba"), json!({"fields": ["t"], "minimum_should_match": "2"}), "")]
#[case::stems(json!("Ging dings"), json!({"fields": ["e"]}), "1:1.14003 3:0.41602 5:0.40211 6:0.63599 7:0.81410 10:1.10292 11:0.44693 23:0.35468")]
#[case::stems_in_the_first_field(json!("Ging dings"), json!({"fields": ["e", "t"]}), "1:1.14003 3:0.41602 5:0.40211 6:0.63599 7:0.81410 10:1.10292 11:0.44693 23:0.35468")]
#[case::analyzer_of_the_document(json!({"doc": {"e": "dings"}, "per_field_analyzer": {"e": "standard"}}), json!({"fields": ["e"]}), "")]
#[case::analyzer_of_the_field(json!({"doc": {"e": "dings"}}), json!({"fields": ["e"]}), "1:0.44693 3:0.41602 5:0.40211 6:0.63599 11:0.44693 23:0.35468")]
#[case::another_analyzer(json!({"doc": {"t": "dings bat"}, "per_field_analyzer": {"t": "english"}}), json!({"fields": ["t"]}), "0:0.27836 1:1.07744 3:1.12022 4:0.49932 5:0.30555 6:1.47949 10:0.90134 13:0.23630 14:0.42369 20:0.82615 21:0.29132 23:0.32125")]
fn scores_are_those_of_opensearch(
    texts: Texts,
    #[case] like: Value,
    #[case] more: Value,
    #[case] scores: &str,
) {
    let mut all = json!({"minimum_should_match": 1, "include": true});
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    assert_eq!(texts.found(&asked(&like, &all)), scores);
}

#[rstest]
fn queries_are_refused_as_by_opensearch() {
    check_refused(include_str!("tests/refused.json"), |rest| {
        format!("{{\"more_like_this\": {rest}}}")
    });
}

/// The ids of what a query finds.
fn ids(found: &str) -> Vec<&str> {
    let hits = found.split_whitespace();
    hits.map(|hit| hit.split(':').next().unwrap()).collect()
}

#[rstest]
#[case::number(json!({"like": "ba", "fields": ["i"]}), "more_like_this only supports text/keyword fields: [i]")]
#[case::id(json!({"like": "ba", "fields": ["_id"]}), "more_like_this only supports text/keyword fields: [_id]")]
#[case::without_scores(json!({"like": "ba", "fields": ["m"]}), "more_like_this only supports text/keyword fields: [m]")]
#[case::unread(
    json!({"like": {"_id": "1"}, "fields": ["t"]}),
    "[more_like_this] with a document of an index is not supported here by Edgewit"
)]
#[case::without_routing(
    json!({"like": {"_id": "1", "_edgewit_refused": ["x", "routing is required for [i]/[1]"]}}),
    "routing is required for [i]/[1]"
)]
fn queries_that_an_index_refuses(texts: Texts, #[case] query: Value, #[case] why: &str) {
    let found = texts.found(&json!({ "more_like_this": query }));
    assert_eq!(found, format!("! failed to create query: {why}"));
}

#[rstest]
#[case::minimum(json!({"minimum_should_match": "x"}), "! For input string: \"x\"")]
#[case::boost(json!({"boost_terms": -1}), "! boost must be a positive float, got -1.0")]
fn values_that_a_shard_refuses(texts: Texts, #[case] more: Value, #[case] why: &str) {
    assert_eq!(texts.found(&asked(&json!("ba"), &more)), why);
}

/// Documents as the server puts them into the request, with the words that it read.
#[rstest]
#[case::of_this_index(json!({"_id": "0", "_edgewit_shape": {"i": {"t": {"ba": 1}}}}), json!({"doc": {"t": "ba"}}))]
#[case::of_the_index_it_names(
    json!({"_id": "0", "_index": "x", "_edgewit_shape": {"": {"t": {"ba": 1}}}}), json!({"doc": {"t": "ba"}})
)]
#[case::of_another_index(json!({"_id": "0", "_edgewit_shape": {"x": {"t": {"ba": 1}}}}), json!("zebra"))]
#[case::other_fields_too(
    json!({"_id": "0", "_edgewit_shape": {"i": {"t": {"ba": 1}, "u": {"da": 1}}}}), json!({"doc": {"t": "ba"}})
)]
#[case::fields_that_it_names(
    json!({"_id": "0", "fields": ["u"], "_edgewit_shape": {"i": {"u": {"da": 1}}}}), json!({"doc": {"u": "da"}})
)]
fn a_document_of_an_index_is_like_its_words(
    texts: Texts,
    #[case] of_index: Value,
    #[case] same: Value,
) {
    let found = |like: &Value| texts.found(&asked(like, &json!({"include": true})));
    assert_eq!(found(&of_index), found(&same));
}

#[rstest]
fn what_is_liked_is_left_out(texts: Texts) {
    let item = json!({"_id": "0", "_edgewit_shape": {"i": {"t": {"ba": 1, "da": 1, "be": 1}}}});
    let more = json!({"minimum_should_match": 1});
    let mut with = more.clone();
    with["include"] = json!(true);
    let (without, with) = (
        texts.found(&asked(&item, &more)),
        texts.found(&asked(&item, &with)),
    );
    let mut expected = ids(&with);
    assert!(expected.contains(&"0"), "{with}");
    expected.retain(|id| *id != "0");
    assert_eq!(ids(&without), expected);
}

#[rstest]
#[case::alias(json!({"fields": ["al"]}))]
#[case::among_others(json!({"fields": ["i", "t"], "fail_on_unsupported_field": false}))]
#[case::unknown_analyzer(json!({"analyzer": "missing"}))]
#[case::null(json!({"unlike": null, "analyzer": null}))]
#[case::name(json!({"_name": "x"}))]
#[case::no_length(json!({"min_word_length": -1, "max_word_length": 0}))]
#[case::unlike_of_a_document(json!({"unlike": {"doc": {"t": "ba"}}}))]
#[case::beside_objects(json!({"fields": ["t", "o.t"]}))]
fn parameters_that_change_nothing(texts: Texts, #[case] more: Value) {
    let like = json!("ba da");
    let found = texts.found(&asked(&like, &json!({})));
    assert_ne!(found, "");
    assert_eq!(texts.found(&asked(&like, &more)), found);
}

#[rstest]
#[case::no_field(json!({"fields": ["i"], "fail_on_unsupported_field": false}))]
#[case::unmapped(json!({"fields": ["missing"]}))]
#[case::objects(json!({"fields": ["o.t"]}))]
#[case::unlike(json!({"unlike": ["ba", "da"]}))]
#[case::stopped(json!({"stop_words": ["ba", "da"]}))]
#[case::longer(json!({"min_word_length": 3}))]
#[case::shorter(json!({"max_word_length": 1}))]
#[case::more_often(json!({"min_term_freq": 2}))]
#[case::common(json!({"max_doc_freq": -1}))]
#[case::defaults(json!({"min_term_freq": null, "min_doc_freq": null}))]
fn parameters_that_leave_no_words(texts: Texts, #[case] more: Value) {
    assert_eq!(texts.found(&asked(&json!("ba da"), &more)), "");
}

#[rstest]
#[case::texts(json!(["a b", 5]), json!({}), "like:[a b, 5]")]
#[case::boost(json!("a"), json!({"boost": 2}), "(like:[a])^2.0")]
#[case::document(json!([{"_id": "1"}, "a"]), json!({}), "-_id:([fe 1f]) like:[a]")]
#[case::document_included(json!({"_id": "1"}), json!({"include": true}), "like:null")]
fn a_query_is_shown(
    texts: Texts,
    #[case] like: Value,
    #[case] more: Value,
    #[case] expected: &str,
) {
    assert_eq!(texts.shown(&asked(&like, &more)), expected);
}

#[rstest]
#[case::words(
    json!({"_index": "i", "term_vectors": {"t": {"terms": {"a": {"term_freq": 2}, "b": {"term_freq": 1}}}, "u": {}}}),
    Some(("i".to_owned(), json!({"t": {"a": 2, "b": 1}, "u": {}})))
)]
#[case::missing(json!({"_index": "i", "found": false}), None)]
fn words_are_read_from_an_answer(#[case] answer: Value, #[case] expected: Option<(String, Value)>) {
    assert_eq!(found(&answer), expected);
}

/// Five objects with "ba" in four documents, and four with "da" in as many.
#[fixture]
fn objects(texts: Texts) -> Texts {
    for (id, words) in [
        (90, ["ba da", "zu"]),
        (91, ["ba da", "zu"]),
        (92, ["ba da", "zu"]),
        (93, ["ba", "ba"]),
        (94, ["da", "zu"]),
    ] {
        let objects = words.map(|words| json!({"t": words}));
        texts.write(&id.to_string(), &json!({"o": objects}));
    }
    texts
}

/// `more_like_this` for `like` in the objects, for words that at least five of them have.
fn in_objects(like: &str) -> Value {
    let more = json!({"fields": ["o.t"], "min_doc_freq": 5});
    json!({"nested": {"path": "o", "query": asked(&json!(like), &more)}})
}

/// Which words are chosen goes by all objects, not by those of the documents that are left to look at.
#[rstest]
#[case::filter(json!({"filter": [{"ids": {"values": ["91"]}}, in_objects("ba")]}), &["91"])]
#[case::excluded(json!({"must": [{"ids": {"values": ["91"]}}], "must_not": [in_objects("ba")]}), &[])]
#[case::score(json!({"filter": [{"ids": {"values": ["91"]}}], "must": [in_objects("ba")]}), &["91"])]
#[case::beside_other_objects(json!({
    "must": [in_objects("ba")],
    "filter": [{"nested": {"path": "o", "query": {"match": {"o.t": "da"}}}}],
}), &["90", "91", "92"])]
#[case::rare(json!({"filter": [in_objects("da")]}), &[])]
fn words_are_chosen_by_all_objects(objects: Texts, #[case] bool: Value, #[case] expected: &[&str]) {
    assert_eq!(ids(&objects.found(&json!({ "bool": bool }))), expected);
}

#[rstest]
fn words_of_objects_find_no_document(objects: Texts) {
    let like = |fields: &Value| {
        let item = json!({"_id": "x", "_edgewit_shape": {"i": fields}});
        let mut query = asked(&item, &json!({"minimum_should_match": 1}));
        query["more_like_this"]["fields"] = Value::Null;
        objects.found(&query)
    };
    let found = like(&json!({"t": {"ba": 1}}));
    assert_ne!(found, "");
    assert_eq!(
        like(&json!({"t": {"ba": 1}, "o.t": {"ba": 1, "da": 1}})),
        found
    );
}

/// Where the query on the objects may stand.
#[rstest]
#[case::bool(&|like| json!({"bool": {"must_not": [{"match_none": {}}], "filter": [like]}}))]
#[case::dis_max(&|like| json!({"dis_max": {"queries": [like]}}))]
#[case::boosting(&|like| json!({"boosting": {"positive": like, "negative": {"match_none": {}}, "negative_boost": 1}}))]
#[case::function_score(&|like| json!({"function_score": {"query": like}}))]
#[case::constant_score(&|like| json!({"constant_score": {"filter": like}}))]
fn words_are_chosen_by_all_objects_inside(objects: Texts, #[case] around: &dyn Fn(Value) -> Value) {
    let more = json!({"fields": ["o.t"], "min_doc_freq": 5});
    let inner = around(asked(&json!("ba"), &more));
    let nested = json!({"nested": {"path": "o", "query": inner}});
    let query = json!({"bool": {"filter": [{"ids": {"values": ["91"]}}, nested]}});
    assert_eq!(ids(&objects.found(&query)), ["91"]);
}

/// With `dfs_query_then_fetch` only the objects that may match are read, as on a large shard, and documents are counted.
#[rstest]
#[case::enough("ba", 4, &["91"])]
#[case::too_few("ba", 5, &[])]
#[case::several_words("ba da zu", 4, &["91"])]
fn words_are_chosen_by_documents_when_not_all_objects_are_read(
    objects: Texts,
    #[case] like: &str,
    #[case] least: i32,
    #[case] expected: &[&str],
) {
    let more = json!({"fields": ["o.t"], "min_doc_freq": least, "max_query_terms": 1});
    let nested = json!({"nested": {"path": "o", "query": asked(&json!(like), &more)}});
    let query = json!({"bool": {"filter": [{"ids": {"values": ["91"]}}], "must": [nested]}});
    assert_eq!(ids(&objects.found_with(&query, true)), expected);
}
