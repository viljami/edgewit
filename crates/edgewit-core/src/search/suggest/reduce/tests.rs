use rstest::rstest;
use serde_json::{Value, json};

use super::super::{Choice, Entry, parse};
use crate::{error::IndexError, json_tree};

fn entry(text: &str, cutoff: f64, choices: &[(&str, f32, Option<u64>)]) -> Entry {
    let choice = |(text, score, freq): &(&str, f32, Option<u64>)| Choice {
        text: (*text).to_owned(),
        score: *score,
        freq: *freq,
        highlighted: None,
    };
    Entry {
        text: text.to_owned(),
        offset: 0,
        length: text.len(),
        cutoff,
        choices: choices.iter().map(choice).collect(),
    }
}

/// The answer's `s`, asked for as `suggester`, from the entries of each shard.
fn reduced(suggester: &Value, shards: Vec<Vec<Entry>>) -> Result<Value, IndexError> {
    let body = json!({"suggest": {"s": suggester}}).to_string();
    let body = json_tree::parse(&body).unwrap();
    let suggest = parse(&body.fields().unwrap()[0]).unwrap();
    let shards = shards
        .into_iter()
        .map(|entries| (vec![entries], Vec::new()))
        .collect();
    super::reduce(&suggest, shards).map(|shown| shown.unwrap()["s"].clone())
}

fn texts(shown: &Value) -> Vec<&str> {
    let options = shown[0]["options"].as_array().unwrap();
    options
        .iter()
        .map(|option| option["text"].as_str().unwrap())
        .collect()
}

#[test]
fn a_word_of_two_shards_is_in_the_documents_of_both() {
    let term = json!({"term": {"field": "t"}});
    let first = [("noble", 0.75, Some(1)), ("nobly", 0.75, Some(1))];
    let second = [("nobel", 0.75, Some(2)), ("nobly", 0.75, Some(2))];
    let shards = vec![
        vec![entry("nobl", 0.0, &first)],
        vec![entry("nobl", 0.0, &second)],
    ];

    let shown = reduced(&term, shards).unwrap();

    assert_eq!(
        shown,
        json!([{"text": "nobl", "offset": 0, "length": 4, "options": [
            {"text": "nobly", "score": 0.75, "freq": 3},
            {"text": "nobel", "score": 0.75, "freq": 2},
            {"text": "noble", "score": 0.75, "freq": 1},
        ]}])
    );
}

#[rstest]
#[case::by_score("score", &["b", "a"])]
#[case::by_frequency("frequency", &["a", "b"])]
fn the_words_of_all_shards_are_in_order(#[case] sort: &str, #[case] expected: &[&str]) {
    let term = json!({"term": {"field": "t", "sort": sort}});
    let shards = vec![
        vec![entry("x", 0.0, &[("a", 0.5, Some(9))])],
        vec![entry("x", 0.0, &[("b", 0.75, Some(1))])],
    ];

    assert_eq!(texts(&reduced(&term, shards).unwrap()), expected);
}

/// The cutoff is the highest of any shard; a text in two shards has its better score.
#[test]
fn a_phrase_is_above_the_cutoff_of_every_shard() {
    let phrase = json!({"phrase": {"field": "t", "size": 2}});
    let first = [("both", 0.25, None), ("low", 0.125, None)];
    let second = [("a", 0.5, None), ("both", 0.75, None), ("c", 0.375, None)];
    let shards = vec![
        vec![entry("x", 0.0625, &first)],
        vec![entry("x", 0.125, &second)],
    ];

    let shown = reduced(&phrase, shards).unwrap();

    assert_eq!(texts(&shown), ["both", "a"]);
    assert_eq!(
        shown[0]["options"][0],
        json!({"text": "both", "score": 0.75})
    );
}

#[test]
fn a_score_at_the_cutoff_is_not_above_it() {
    let phrase = json!({"phrase": {"field": "t"}});
    let shard = || vec![entry("x", 0.25, &[("b", 0.25, None), ("a", 0.5, None)])];

    let shown = reduced(&phrase, vec![shard(), shard()]).unwrap();

    assert_eq!(texts(&shown), ["a"]);
}

/// The choices of one shard are as it gave them.
#[test]
fn one_shard_has_its_own_order() {
    let phrase = json!({"phrase": {"field": "t", "size": 2}});
    let choices = [("c", 0.25, None), ("a", 0.5, None), ("b", 0.75, None)];

    let shown = reduced(&phrase, vec![vec![entry("x", 0.9, &choices)]]).unwrap();

    assert_eq!(texts(&shown), ["c", "a"]);
}

#[rstest]
#[case::another_word(vec![entry("7nobl", 0.0, &[])], "entries", "text actual [7nobl] expected [nobl]")]
#[case::another_count(vec![], "result", "sizes actual [0] expected [1]")]
fn texts_split_in_different_ways_do_not_go_together(
    #[case] other: Vec<Entry>,
    #[case] what: &str,
    #[case] expected: &str,
) {
    let term = json!({"term": {"field": "t"}});

    let error = reduced(&term, vec![vec![entry("nobl", 0.0, &[])], other]).unwrap_err();

    assert_eq!(
        error.failure(),
        format!(
            "Can't merge suggest {what}, this might be caused by suggest calls across multiple indices with different \
             analysis chains. Suggest entries have different {expected}"
        )
    );
}

/// With `prune`, a text is found by `collate` when it is on any shard.
#[rstest]
#[case::on_one([1, 0], true)]
#[case::on_both([1, 1], true)]
#[case::on_none([0, 0], false)]
fn a_phrase_says_whether_any_shard_finds_it(#[case] found: [u64; 2], #[case] expected: bool) {
    let phrase = json!({"phrase": {"field": "t"}});
    let on = |found| vec![entry("x", 0.0, &[("a", 0.5, Some(found))])];

    let shown = reduced(&phrase, found.map(on).to_vec()).unwrap();

    let option = json!({"text": "a", "score": 0.5, "collate_match": expected});
    assert_eq!(shown[0]["options"], json!([option]));
}
