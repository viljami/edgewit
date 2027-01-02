//! Token filters against what OpenSearch 3.10.1's `_analyze` returned for the same tokens. What each filter does with its
//! settings is in the compat tests (`analysis_filters.rs`).

use rstest::rstest;
use serde_json::{Value, json};

use super::Filter;
use crate::analysis::{
    budget::MAX_BYTES,
    chain::{Chain, Component},
    differences::Differences,
    params::Params,
    refusal::Refusal,
    tokenizer::Tokenizer,
};

fn define(settings: &Value) -> Result<Option<Filter>, Refusal> {
    let kind = settings["type"].as_str().unwrap();
    let params = Params::new(settings.as_object().unwrap());
    Filter::define("it", kind, &params, &Differences::default())
}

fn after(filter: Filter, text: &str) -> Vec<(String, u32)> {
    let chain = Chain {
        char_filters: Vec::new(),
        tokenizer: Component::new("whitespace", Tokenizer::Whitespace(255)),
        filters: vec![Component::new("it", filter)],
    };
    let tokens = chain.run(text).list;
    tokens
        .into_iter()
        .map(|token| (token.text, token.position))
        .collect()
}

#[rstest]
#[case::lowercase(json!({"type": "lowercase"}), "Ab İ", &[("ab", 0), ("i", 1)])]
#[case::uppercase(json!({"type": "uppercase"}), "ab ß ŉ", &[("AB", 0), ("ß", 1), ("ŉ", 2)])]
#[case::stop_keeps_gaps(json!({"type": "stop"}), "the fox and dog", &[("fox", 1), ("dog", 3)])]
#[case::stop_is_case_sensitive(json!({"type": "stop"}), "The fox", &[("The", 0), ("fox", 1)])]
#[case::stop_ignore_case(
    json!({"type": "stop", "stopwords": ["the", "A"], "ignore_case": true}),
    "The A an",
    &[("an", 2)]
)]
#[case::keep(json!({"type": "keep", "keep_words": ["a"]}), "a b", &[("a", 0)])]
fn filters(#[case] settings: Value, #[case] text: &str, #[case] expected: &[(&str, u32)]) {
    let filter = define(&settings).unwrap().unwrap();
    let expected: Vec<(String, u32)> = expected
        .iter()
        .map(|&(word, position)| (word.to_owned(), position))
        .collect();

    assert_eq!(after(filter, text), expected);
}

#[rstest]
#[case::builtin("lowercase", true)]
#[case::with_defaults_of_its_own("truncate", true)]
#[case::needs_settings("keep", false)]
#[case::unknown("nope", false)]
fn filters_by_name(#[case] name: &str, #[case] found: bool) {
    assert_eq!(Filter::named(name).unwrap().is_some(), found);
}

/// OpenSearch cuts a pattern such as `internat*` only with a `truncate` that the index defines.
#[rstest]
#[case::defined(define(&json!({"type": "truncate", "length": 3})), true)]
#[case::builtin(Filter::named("truncate"), false)]
#[case::stemmer(Filter::named("porter_stem"), false)]
#[case::folding(Filter::named("asciifolding"), true)]
fn filters_of_patterns(#[case] filter: Result<Option<Filter>, Refusal>, #[case] normalizes: bool) {
    assert_eq!(filter.unwrap().unwrap().normalizes(), normalizes);
}

#[rstest]
#[case::neither(json!({"type": "keep"}), "keep requires either `keep_words` or `keep_words_path` to be configured")]
#[case::both(json!({"type": "keep", "keep_words": ["a"], "keep_words_path": "a.txt"}), "keep requires either `keep_words` or `keep_words_path` to be configured")]
#[case::outside(json!({"type": "keep", "keep_words_path": "../a.txt"}), "Resource path must be inside config directory: ../a.txt")]
fn words_to_keep(#[case] settings: Value, #[case] reason: &str) {
    assert_eq!(define(&settings).unwrap_err().into_error().reason, reason);
}

/// What OpenSearch has and Edgewit does not is refused by name, never accepted and ignored.
#[rstest]
#[case(json!({"type": "dutch_stem", "stem_exclusion_path": "a.txt"}), "[stem_exclusion_path] is not supported by Edgewit: see the compatibility page")]
fn filters_that_edgewit_does_not_have(#[case] settings: Value, #[case] reason: &str) {
    assert_eq!(define(&settings).unwrap_err().into_error().reason, reason);
}

#[rstest]
#[case::kept(json!({"type": "dutch_stem", "stem_exclusion": ["huizen"]}), "huizen", "huizen")]
#[case::another_case(json!({"type": "dutch_stem", "stem_exclusion": ["Huizen"]}), "huizen", "huiz")]
#[case::none(json!({"type": "french_stem", "stem_exclusion": "_none_"}), "chevaux", "cheval")]
#[case::german(json!({"type": "german_stem", "stem_exclusion": "Tiere,x"}), "Tiere", "Tiere")]
#[case::russian(json!({"type": "russian_stem"}), "книгами", "книг")]
#[case::krovetz(json!({"type": "kstem"}), "libraries", "library")]
fn stemmers_that_spare_some_words(#[case] filter: Value, #[case] word: &str, #[case] stem: &str) {
    let filter = define(&filter).unwrap().unwrap();
    assert!(filter.marks());
    assert_eq!(after(filter, word), [(stem.to_owned(), 0)]);
}

/// With the characters it puts two tokens at one position, and each takes from the budget; without, neither.
#[rstest]
#[case::with_the_characters(true, true, 5)]
#[case::pairs_alone(false, false, 2)]
fn characters_and_pairs(#[case] singles: bool, #[case] flat: bool, #[case] count: usize) {
    let filter = json!({"type": "cjk_bigram", "output_unigrams": singles});
    let chain = Chain {
        char_filters: Vec::new(),
        tokenizer: Component::new("standard", Tokenizer::named("standard").unwrap().unwrap()),
        filters: Vec::new(),
    };
    let mut tokens = chain.run("日本語");
    let before = tokens.budget.clone();
    let mut expected = before.clone();
    if singles {
        for _ in 0..3 {
            expected.spend(3);
            expected.spend(6);
        }
    }
    let filter = define(&filter).unwrap().unwrap();

    filter.apply(&mut tokens);

    assert_eq!((tokens.flat, tokens.list.len()), (flat, count));
    assert_eq!(filter.stacks(), singles);
    assert_eq!(tokens.budget, expected);
    while tokens.budget.spend(MAX_BYTES / 64) {}
    if singles {
        let mut spent = chain.run("日本語");
        spent.budget = tokens.budget;
        filter.apply(&mut spent);
        assert_eq!(spent.list.len(), 2);
    }
}

/// Vowel signs written as two, on the letter KA, as Lucene's `IndicNormalizer` joins them.
#[rstest]
#[case::devanagari_candra_o("\u{915}\u{93E}\u{945}", "\u{915}\u{949}")]
#[case::devanagari_o("\u{915}\u{93E}\u{947}", "\u{915}\u{94B}")]
#[case::devanagari_au("\u{915}\u{93E}\u{948}", "\u{915}\u{94C}")]
#[case::gujarati_candra_o("\u{A95}\u{ABE}\u{AC5}", "\u{A95}\u{AC9}")]
#[case::gujarati_o("\u{A95}\u{ABE}\u{AC7}", "\u{A95}\u{ACB}")]
#[case::gujarati_au("\u{A95}\u{ABE}\u{AC8}", "\u{A95}\u{ACC}")]
#[case::telugu_ee("\u{C15}\u{C46}\u{C55}", "\u{C15}\u{C47}")]
#[case::telugu_ai("\u{C15}\u{C46}\u{C56}", "\u{C15}\u{C48}")]
#[case::kannada_ee("\u{C95}\u{CC6}\u{CD5}", "\u{C95}\u{CC7}")]
#[case::kannada_ai("\u{C95}\u{CC6}\u{CD6}", "\u{C95}\u{CC8}")]
#[case::kannada_o("\u{C95}\u{CC6}\u{CC2}", "\u{C95}\u{CCA}")]
#[case::kannada_oo_of_three("\u{C95}\u{CC6}\u{CC2}\u{CD5}", "\u{C95}\u{CCB}")]
#[case::kannada_oo_and_a_letter("\u{C95}\u{CC6}\u{CC2}\u{CD5}\u{C95}", "\u{C95}\u{CCB}\u{C95}")]
fn indic_vowel_signs_become_one(#[case] written: &str, #[case] joined: &str) {
    let filter = Filter::named("indic_normalization").unwrap().unwrap();
    assert_eq!(after(filter, written), [(joined.to_owned(), 0)]);
}

/// Ja phala, as OpenSearch 3.10.1 writes it.
#[rstest]
#[case::after_the_first_letter("\u{995}\u{9CD}\u{9AF}\u{995}", "\u{995}\u{9C7}\u{995}")]
#[case::takes_the_vowel_sign("\u{995}\u{9CD}\u{9AF}\u{9BE}\u{995}", "\u{995}\u{9C7}\u{995}")]
#[case::silent_later("\u{995}\u{9A4}\u{9CD}\u{9AF}\u{9BE}", "\u{995}\u{9A4}\u{9BE}")]
fn bengali_ja_phala(#[case] written: &str, #[case] normal: &str) {
    let filter = Filter::named("bengali_normalization").unwrap().unwrap();
    assert_eq!(after(filter, written), [(normal.to_owned(), 0)]);
}

mod concatenate;
mod condition;
mod delimited;
mod hunspell;
mod hyphenated;
mod min_hash;
mod several;

#[rstest]
#[case(json!({"type": "snowball"}), "running", "run")]
#[case(json!({"type": "snowball", "name": "french"}), "maisons", "maison")]
#[case(json!({"type": "snowball", "name": "french", "language": "English"}), "running", "run")]
fn snowball_takes_its_language_from_either_setting(
    #[case] settings: Value,
    #[case] word: &str,
    #[case] stem: &str,
) {
    let Some(Filter::Stem(stemmer)) = define(&settings).unwrap() else {
        panic!("no stemmer");
    };
    assert_eq!(stemmer.stem(word), stem);
}
