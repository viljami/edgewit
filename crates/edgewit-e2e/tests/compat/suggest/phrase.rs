//! The `phrase` suggester: a whole text with its unlikely words changed, by how often words follow each other.

use serde_json::{Value, json};

use super::{add, on_a_new_index, suggested};
use crate::index::delete_index_quietly;

/// A `phrase` suggestion for `text` on the shingles of `t`, with these `options`.
fn phrase(text: &str, options: &Value) -> Value {
    let mut phrase = json!({"field": "t.pairs"});
    for (name, value) in options.as_object().into_iter().flatten() {
        phrase[name] = value.clone();
    }
    json!({"s": {"text": text, "phrase": phrase}})
}

#[tokio::test]
async fn a_text_gets_its_likely_words() {
    let shown = on_a_new_index(
        1,
        vec![
            ("one word", phrase("nobl prize", &json!({}))),
            ("one of two words", phrase("nobl prixe", &json!({}))),
            ("two words", phrase("nobl prixe", &json!({"max_errors": 2}))),
            ("a share of the words", phrase("the quik brwn fox jumsp", &json!({"max_errors": 0.6}))),
            ("the same word", phrase("nobl nobl nobl", &json!({"max_errors": 3}))),
            ("three words", phrase("amercan footbal tean", &json!({"max_errors": 3}))),
            ("known words", phrase("noble prize", &json!({}))),
            ("in capitals", phrase("Nobl Prize", &json!({}))),
            ("no text", phrase("", &json!({}))),
            ("beyond ascii", phrase("𝒳𝒴 cafee nobl", &json!({"max_errors": 2}))),
            ("one", phrase("nobl prize", &json!({"size": 1}))),
            ("one a shard", phrase("nobl prize", &json!({"size": 2, "shard_size": 1}))),
            ("tags", phrase("the quik brwn fox jumsp", &json!({"max_errors": 3, "highlight": {"pre_tag": "<b>", "post_tag": "</b>"}}))),
            ("tags around neighbours", phrase("nobl prixe for physcs", &json!({"max_errors": 3, "size": 3, "highlight": {"pre_tag": "<", "post_tag": ">"}}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_likely_a_text_must_be() {
    let shown = on_a_new_index(
        1,
        vec![
            ("any", phrase("noble prize", &json!({"confidence": 0}))),
            (
                "any, with an error",
                phrase(
                    "xor the got jewel",
                    &json!({"confidence": 0, "max_errors": 0.5}),
                ),
            ),
            (
                "twice the text",
                phrase("nobl prize", &json!({"confidence": 2})),
            ),
            (
                "many times the text",
                phrase("nobl prize", &json!({"confidence": 40})),
            ),
            (
                "likely misspelled",
                phrase("nobl prize", &json!({"real_word_error_likelihood": 0.5})),
            ),
            (
                "above one",
                phrase("nobl prize", &json!({"real_word_error_likelihood": 1.5})),
            ),
            (
                "too many words",
                phrase("nobl prize", &json!({"token_limit": 2})),
            ),
            (
                "just enough words",
                phrase("nobl prize", &json!({"token_limit": 3})),
            ),
            ("ten words", phrase("nobl a b c d e f g h i", &json!({}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_words_that_follow_count() {
    let smooth = |smoothing: Value| {
        phrase(
            "nobl prixe winer",
            &json!({"max_errors": 3, "confidence": 0, "smoothing": smoothing}),
        )
    };
    let gram = |options: Value| {
        phrase(
            "the quik brwn fox",
            &json!({"max_errors": 2, "gram_size": options}),
        )
    };
    let shown = on_a_new_index(
        1,
        vec![
            ("none named", smooth(json!({}))),
            ("laplace", smooth(json!({"laplace": {}}))),
            ("laplace, alpha", smooth(json!({"laplace": {"alpha": 0.9}}))),
            ("laplace, below 0", smooth(json!({"laplace": {"alpha": -1}}))),
            ("stupid_backoff", smooth(json!({"stupid_backoff": {}}))),
            ("stupid_backoff, discount", smooth(json!({"stupid_backoff": {"discount": 0.1}}))),
            ("linear", smooth(json!({"linear": {"trigram_lambda": 0.5, "bigram_lambda": 0.25, "unigram_lambda": 0.25}}))),
            ("words alone", gram(json!(1))),
            ("pairs", gram(json!(2))),
            ("threes", gram(json!(3))),
            ("a separator", phrase("nobl prize", &json!({"separator": "_"}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn how_a_field_splits_its_text() {
    let on = |field: &str, options: Value| {
        let mut options = options;
        options["field"] = json!(field);
        phrase("nobl prize", &options)
    };
    let shown = on_a_new_index(
        1,
        vec![
            ("words", on("t", json!({}))),
            ("an analyzer", on("t.pairs", json!({"analyzer": "standard"}))),
            ("synonyms", phrase("fst prize", &json!({"field": "t.same", "direct_generator": [{"field": "t", "min_word_length": 3}]}))),
            ("known synonyms", phrase("fast browm", &json!({"field": "t.same", "max_errors": 2, "confidence": 0}))),
            ("shingles as words", on("t.pairs", json!({"force_unigrams": false}))),
            ("only shingles", on("t.only_pairs", json!({}))),
            ("only shingles, as words", on("t.only_pairs", json!({"force_unigrams": false}))),
            ("only shingles, words from another field", on("t.only_pairs", json!({"direct_generator": [{"field": "t"}]}))),
            ("a keyword", on("k", json!({}))),
            ("a number", on("n", json!({}))),
            ("a field without words", on("o.inner", json!({}))),
            ("no such field", on("zz", json!({}))),
            ("no such analyzer", on("t", json!({"analyzer": "nope"}))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn where_words_come_from() {
    let from = |text: &str, generators: Value| {
        phrase(
            text,
            &json!({"direct_generator": generators, "max_errors": 2}),
        )
    };
    let shown = on_a_new_index(
        1,
        vec![
            ("known words too", from("noble price", json!([{"field": "t", "suggest_mode": "always", "max_term_freq": 5}]))),
            ("more frequent words", from("noble price", json!([{"field": "t", "suggest_mode": "popular", "max_term_freq": 5}]))),
            ("short words", from("te nobl prize", json!([{"field": "t", "min_word_length": 1, "size": 10, "max_edits": 1}]))),
            ("one a word", from("nobl prixe", json!([{"field": "t", "size": 1}]))),
            ("two fields", from("mobel prise", json!([
                {"field": "t.pairs"},
                {"field": "t.backwards", "suggest_mode": "always", "pre_filter": "backwards", "post_filter": "backwards"},
            ]))),
            ("a filter that adds words", from("nobl prixe", json!([{"field": "t", "post_filter": "same"}]))),
            ("a distance", from("nobl prixe", json!([{"field": "t", "string_distance": "jaro_winkler", "sort": "frequency"}]))),
            ("a frequency", from("nobl prixe", json!([{"field": "t", "min_doc_freq": 2, "accuracy": 0.3}]))),
            ("no such field", from("nobl prize", json!([{"field": "zz"}]))),
            ("one of two fields", from("nobl prize", json!([{"field": "zz"}, {"field": "t"}]))),
            ("no fields", from("nobl prize", json!([]))),
        ],
    )
    .await;
    insta::assert_json_snapshot!(shown);
}

#[tokio::test]
async fn the_answers_of_shards_and_segments_are_one() {
    let texts = || {
        vec![
            ("two words", phrase("nobl prixe", &json!({"max_errors": 2}))),
            (
                "two of them",
                phrase("nobl prixe", &json!({"max_errors": 2, "size": 2})),
            ),
            (
                "a likely one",
                phrase("nobl prixe", &json!({"max_errors": 2, "confidence": 0.1})),
            ),
        ]
    };
    let shards = super::index(3).await;
    let segments = super::index(1).await;
    add(&segments, &["a nobel idea", "a noble prize"], 100).await;
    let both = format!("{shards},{segments}");
    let shown = json!({
        "three shards": suggested(&shards, texts()).await,
        "two segments": suggested(&segments, texts()).await,
        "two indices": suggested(&both, texts()).await,
    });
    delete_index_quietly(&shards).await;
    delete_index_quietly(&segments).await;
    insta::assert_json_snapshot!(shown);
}
