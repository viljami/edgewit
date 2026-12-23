//! The `term` suggester: for each word, the words of the field at most two edits away.

use serde_json::{Value, json};

use super::{on_a_new_index, suggested};
use crate::index::delete_index_quietly;

/// A `term` suggestion for `text` on `t`, with these `options`.
fn term(text: &str, options: &Value) -> Value {
    let mut term = json!({"field": "t"});
    for (name, value) in options.as_object().into_iter().flatten() {
        term[name] = value.clone();
    }
    json!({"s": {"text": text, "term": term}})
}

#[tokio::test]
async fn words_a_field_does_not_have_get_near_ones() {
    let shown = on_a_new_index(
        1,
        vec![
            ("one unknown word", term("nobl prize", &json!({}))),
            ("two unknown words", term("americn footbal", &json!({}))),
            ("twice", term("nobl nobl", &json!({}))),
            ("no words", term("  ", &json!({}))),
            ("no text", term("", &json!({}))),
            ("in capitals", term("PRIZZE", &json!({}))),
            ("beyond ascii", term("strase naive cafe\u{301}", &json!({}))),
            (
                "two units a letter",
                term(
                    "a \u{1d4b3}\u{1d4b4}\u{1d4b5} b",
                    &json!({"min_word_length": 3}),
                ),
            ),
            ("one", term("nobl prize", &json!({"size": 1}))),
            ("size as text", term("nobl prize", &json!({"size": "1"}))),
            ("one a shard", term("nobl prize", &json!({"shard_size": 1}))),
            (
                "one a shard of two",
                term("priza", &json!({"shard_size": 1, "size": 2})),
            ),
            (
                "few looked at",
                term("priza", &json!({"max_inspections": 1, "shard_size": 2})),
            ),
        ],
    )
    .await;
    assert_eq!(shown["one"]["s"][0][1].as_array().unwrap().len(), 1);
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_near_a_word_must_be() {
    let shown = on_a_new_index(
        1,
        vec![
            ("one edit", term("amercn prizzed", &json!({"max_edits": 1}))),
            ("another first letter", term("mobel", &json!({}))),
            ("no prefix", term("mobel", &json!({"prefix_length": 0}))),
            (
                "a prefix of three",
                term("nobek", &json!({"prefix_length": 3})),
            ),
            (
                "a prefix of four",
                term("nobek", &json!({"prefix_length": 4})),
            ),
            ("short words", term("te fo", &json!({"min_word_length": 2}))),
            ("shorter than a word", term("te fo prizz", &json!({}))),
            ("accuracy", term("nobl prizzed", &json!({"accuracy": 0.8}))),
            ("exact accuracy", term("nobl", &json!({"accuracy": "0.75"}))),
            (
                "any accuracy",
                term(
                    "te",
                    &json!({"accuracy": 0, "min_word_length": 1, "prefix_length": 0}),
                ),
            ),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn which_words_get_others() {
    let shown = on_a_new_index(
        1,
        vec![
            (
                "missing",
                term("noble pric", &json!({"suggest_mode": "missing"})),
            ),
            (
                "popular",
                term(
                    "noble price pric",
                    &json!({"suggest_mode": "popular", "max_term_freq": 4}),
                ),
            ),
            (
                "always",
                term(
                    "noble prices pric",
                    &json!({"suggest_mode": "ALWAYS", "max_term_freq": 4}),
                ),
            ),
            (
                "always, but not frequent",
                term("prize", &json!({"suggest_mode": "always"})),
            ),
            (
                "up to a number",
                term(
                    "prize",
                    &json!({"suggest_mode": "always", "max_term_freq": 1}),
                ),
            ),
            (
                "up to a share",
                term(
                    "prize",
                    &json!({"suggest_mode": "always", "max_term_freq": 0.5}),
                ),
            ),
            (
                "in two documents",
                term("nobl pric", &json!({"min_doc_freq": 2})),
            ),
            (
                "in a share",
                term("nobl pric", &json!({"min_doc_freq": 0.2})),
            ),
            (
                "popular in a share",
                term(
                    "price",
                    &json!({"suggest_mode": "popular", "min_doc_freq": 0.2, "max_term_freq": 3}),
                ),
            ),
            ("by score", term("pric", &json!({"sort": "score"}))),
            ("by frequency", term("pric", &json!({"sort": "Frequency"}))),
            (
                "the most frequent of a shard",
                term("pric", &json!({"sort": "frequency", "shard_size": 1})),
            ),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_distances_are_measured() {
    let by = |distance: &str| {
        let options = json!({"string_distance": distance, "prefix_length": 0, "max_inspections": 1, "shard_size": 3});
        term("noblr prixe warnin naivee 𝒳𝒴𝒵x fotballs", &options)
    };
    let shown = on_a_new_index(
        1,
        vec![
            ("internal", by("internal")),
            ("damerau_levenshtein", by("damerau_levenshtein")),
            ("levenshtein", by("Levenshtein")),
            ("jaro_winkler", by("jaro_winkler")),
            ("ngram", by("ngram")),
            ("ngram of a letter", term("a te", &json!({"string_distance": "ngram", "min_word_length": 1, "prefix_length": 0, "accuracy": 0}))),
            ("jaro_winkler of little", term("te", &json!({"string_distance": "jaro_winkler", "min_word_length": 1, "prefix_length": 0, "accuracy": 0}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn the_words_come_from_an_analyzer() {
    let on = |field: &str, text: &str, options: Value| {
        let mut options = options;
        options["field"] = json!(field);
        term(text, &options)
    };
    let shown = on_a_new_index(
        1,
        vec![
            (
                "the one named",
                on("t", "nobl prize", json!({"analyzer": "keyword"})),
            ),
            ("backwards", on("t.backwards", "nobxl", json!({}))),
            (
                "synonyms",
                on("t.same", "fast fst", json!({"min_word_length": 3})),
            ),
            ("shingles", on("t.pairs", "nobl prize", json!({}))),
            ("a keyword", on("k", "nobla", json!({}))),
            ("a keyword of two words", on("k", "nobla prize", json!({}))),
            ("a normalized keyword", on("low", "WINTAR", json!({}))),
            ("a number", on("n", "12 13", json!({}))),
            (
                "a field without words",
                on("o.inner", "nobl prize", json!({})),
            ),
            ("an object", on("o", "nobl", json!({}))),
            ("no such field", on("zz", "nobl", json!({}))),
            (
                "no such analyzer",
                on("t", "nobl", json!({"analyzer": "nope"})),
            ),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn every_suggestion_has_its_name() {
    let t = json!({"field": "t"});
    let two = json!({"text": "nobl", "b": {"term": t}, "a": {"text": "prizz", "term": t}});
    let shown = on_a_new_index(
        1,
        vec![
            ("a text for all", two),
            ("the text last", json!({"b": {"term": t}, "text": 5})),
            ("a prefix", json!({"a": {"prefix": "nobl", "term": t}})),
            ("a regex", json!({"a": {"regex": "nobl", "term": t}})),
            (
                "a prefix and a text",
                json!({"a": {"regex": "x", "prefix": "y", "text": "nobl", "term": t}}),
            ),
            ("a number", json!({"a": {"text": 12, "term": t}})),
            ("no text", json!({"a": {"term": t}})),
            ("a null text", json!({"a": {"text": null, "term": t}})),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn the_answers_of_shards_and_indices_are_one() {
    let index = super::index(3).await;
    let other = super::index(1).await;
    let both = format!("{index},{other}");
    let words = || {
        vec![
            ("near words", term("nobl pric americn", &json!({}))),
            (
                "two of them",
                term("nobl pric americn", &json!({"size": 2})),
            ),
            (
                "by frequency",
                term(
                    "nobl pric americn",
                    &json!({"sort": "frequency", "size": 2}),
                ),
            ),
        ]
    };
    let shown = json!({"three shards": suggested(&index, words()).await, "two indices": suggested(&both, words()).await});
    delete_index_quietly(&index).await;
    delete_index_quietly(&other).await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn what_a_term_suggestion_refuses() {
    let with = |options: Value| term("nobl", &options);
    let shown = on_a_new_index(
        1,
        vec![
            ("size 0", with(json!({"size": 0}))),
            ("shard_size 0", with(json!({"shard_size": 0}))),
            ("accuracy 2", with(json!({"accuracy": 2}))),
            ("accuracy text", with(json!({"accuracy": "x"}))),
            ("max_edits 3", with(json!({"max_edits": 3}))),
            ("max_inspections -1", with(json!({"max_inspections": -1}))),
            ("prefix_length -1", with(json!({"prefix_length": -1}))),
            ("min_word_length 0", with(json!({"min_word_length": 0}))),
            ("max_term_freq -1", with(json!({"max_term_freq": -1}))),
            ("max_term_freq 1.5", with(json!({"max_term_freq": 1.5}))),
            ("min_doc_freq -1", with(json!({"min_doc_freq": -1}))),
            ("min_doc_freq 1.5", with(json!({"min_doc_freq": 1.5}))),
            ("sort", with(json!({"sort": "x"}))),
            ("suggest_mode", with(json!({"suggest_mode": "x"}))),
            ("string_distance", with(json!({"string_distance": "X"}))),
            ("another option", with(json!({"foo": 1}))),
            ("a list", with(json!({"size": [1]}))),
            ("an object", with(json!({"field": {"a": 1}}))),
            ("an empty field", with(json!({"field": ""}))),
            ("no field", json!({"a": {"text": "x", "term": {}}})),
            ("no suggester", json!({"a": {"text": "x"}})),
            (
                "another suggester",
                json!({"a": {"text": "x", "foo": {"field": "t"}}}),
            ),
            (
                "another key",
                json!({"a": {"text": "x", "foo": 1, "term": {"field": "t"}}}),
            ),
            (
                "a suggester that is a number",
                json!({"a": {"text": "x", "term": 1}}),
            ),
            ("a text", json!({"a": "x"})),
            ("a list of suggestions", json!({"a": [1]})),
            ("no object", json!("x")),
            ("a list for all", json!([])),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}
