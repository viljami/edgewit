//! What an index finds under a name. The errors for wrong definitions are in the compat tests (`analysis_errors.rs`).

use std::{fs, sync::Arc};

use rstest::rstest;
use serde_json::{Value, json};

use super::Analyzers;
use crate::{
    analysis::{definitions::Definitions, dictionaries::tests::folder, differences::Differences},
    error::IndexError,
};

fn definitions(settings: &[(&str, Value)]) -> Definitions {
    let mut definitions = Definitions::default();
    for (key, value) in settings {
        definitions.set(key, value);
    }
    definitions
}

fn build(settings: &[(&str, Value)]) -> Result<Arc<Analyzers>, IndexError> {
    Analyzers::build(&definitions(settings), Differences::default())
}

fn words(analyzers: &Analyzers, name: &str, text: &str) -> Vec<String> {
    let analyzer = analyzers.analyzer(name).unwrap();
    let tokens = analyzer.analyze(text);
    tokens.into_iter().map(|token| token.text).collect()
}

#[test]
fn an_index_can_define_a_built_in_name_again() {
    let analyzers = build(&[
        ("analyzer.english.tokenizer", json!("whitespace")),
        ("filter.lowercase.type", json!("uppercase")),
        ("analyzer.up.tokenizer", json!("whitespace")),
        ("analyzer.up.filter", json!("lowercase")),
    ])
    .unwrap();

    assert_eq!(words(&analyzers, "english", "The foxes"), ["The", "foxes"]);
    assert_eq!(words(&analyzers, "up", "a fox"), ["A", "FOX"]);
    assert_eq!(words(&analyzers, "finnish", "talossa"), ["talo"]);
    assert!(analyzers.analyzer("nope").is_none());
}

#[rstest]
#[case::none(&[], &["the"], false)]
#[case::defined(&[("analyzer.default.type", json!("whitespace"))], &["The"], false)]
#[case::for_queries(&[("analyzer.default_search.type", json!("whitespace"))], &["the"], true)]
fn default_analyzers(
    #[case] settings: &[(&str, Value)],
    #[case] expected: &[&str],
    #[case] search: bool,
) {
    let analyzers = build(settings).unwrap();
    let tokens = analyzers.default_analyzer().analyze("The");
    let words: Vec<&str> = tokens.iter().map(|token| token.text.as_str()).collect();

    assert_eq!(words, expected);
    assert_eq!(analyzers.default_search().is_some(), search);
}

/// OpenSearch builds the normalizers before it says which analyzers failed.
#[test]
fn a_wrong_normalizer_is_named_before_a_wrong_analyzer() {
    let error = build(&[
        ("analyzer.a.tokenizer", json!("zz")),
        ("normalizer.n.filter", json!("stop")),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "Custom normalizer [n] may not use filter [stop]"
    );
}

#[test]
fn a_gap_below_0_is_refused() {
    let error = build(&[
        ("analyzer.a.tokenizer", json!("standard")),
        ("analyzer.a.position_increment_gap", json!(-1)),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "[position_increment_gap] of [a] must be 0 or more in Edgewit, got [-1]"
    );
}

/// An index keeps its analyzers when `index.max_ngram_diff` or `index.max_shingle_diff` is lowered after it was made.
#[rstest]
#[case::tokenizer(&[
    ("tokenizer.t.type", json!("ngram")),
    ("tokenizer.t.max_gram", json!(5)),
    ("analyzer.a.tokenizer", json!("t")),
])]
#[case::filter(&[
    ("filter.f.type", json!("ngram")),
    ("filter.f.max_gram", json!(5)),
    ("analyzer.a.tokenizer", json!("keyword")),
    ("analyzer.a.filter", json!("f")),
])]
#[case::shingles(&[
    ("filter.f.type", json!("shingle")),
    ("filter.f.max_shingle_size", json!(5)),
    ("analyzer.a.tokenizer", json!("keyword")),
    ("analyzer.a.filter", json!("f")),
])]
#[case::synonyms(&[
    ("filter.f.type", json!("synonym")),
    ("filter.f.synonyms", json!([(0..1001).map(|at| format!("w{at}")).collect::<Vec<_>>().join(",")])),
    ("analyzer.a.tokenizer", json!("standard")),
    ("analyzer.a.filter", json!("f")),
])]
fn an_index_that_exists_keeps_its_long_pieces(#[case] settings: &[(&str, Value)]) {
    let definitions = definitions(settings);
    let limits = Differences {
        ngrams: Some(1),
        shingles: Some(1),
        synonyms: None,
    };

    assert!(Analyzers::build(&definitions, limits).is_err());
    let analyzers = Analyzers::rebuild(&definitions, limits, Differences::ANY).unwrap();
    assert_eq!(analyzers.differences(), limits);
}

/// A synonym filter can name the analyzer that reads its rules, whatever the order of their names.
#[test]
fn synonyms_are_read_by_the_analyzer_they_name() {
    let analyzers = build(&[
        ("analyzer.z.tokenizer", json!("whitespace")),
        ("analyzer.z.filter", json!("uppercase")),
        ("filter.f.type", json!("synonym")),
        ("filter.f.synonyms", json!(["a => b"])),
        ("filter.f.synonym_analyzer", json!("z")),
        ("analyzer.a.tokenizer", json!("whitespace")),
        ("analyzer.a.filter", json!("f")),
    ])
    .unwrap();

    assert_eq!(words(&analyzers, "a", "a A"), ["a", "B"]);
}

#[test]
fn analyzers_cannot_wait_for_each_other() {
    let error = build(&[
        ("filter.f.type", json!("synonym")),
        ("filter.f.synonyms", json!(["a => b"])),
        ("filter.f.synonym_analyzer", json!("b")),
        ("filter.g.type", json!("synonym_graph")),
        ("filter.g.synonyms", json!(["a => b"])),
        ("filter.g.synonym_analyzer", json!("a")),
        ("analyzer.a.tokenizer", json!("whitespace")),
        ("analyzer.a.filter", json!("f")),
        ("analyzer.b.tokenizer", json!("whitespace")),
        ("analyzer.b.filter", json!("g")),
    ])
    .unwrap_err();

    assert_eq!(
        error.reason,
        "Circular analyzer dependency detected via synonym_analyzer: [a, b]"
    );
}

/// An index that exists keeps its analyzers when a file is gone or wrong, and says so; a new one is refused.
#[rstest]
#[case::there("the", None)]
#[case::gone("", Some("IOException while reading rules_path: file not readable"))]
#[case::changed("a", Some("Line [1]: Invalid keyword override rule: a"))]
fn files_of_an_index_that_exists(#[case] text: &str, #[case] refused: Option<&str>) {
    let name = format!("rules-{}.txt", text.len());
    if !text.is_empty() {
        let rules = text.replace("the", "the => it");
        fs::write(folder().path().join(&name), rules).unwrap();
    }
    let definitions = definitions(&[
        ("filter.f.type", json!("stemmer_override")),
        ("filter.f.rules_path", json!(name)),
        ("analyzer.a.tokenizer", json!("standard")),
        ("analyzer.a.filter", json!("f")),
    ]);
    let new = Analyzers::build(&definitions, Differences::default());
    assert_eq!(new.err().map(|error| error.reason).as_deref(), refused);

    let limits = Differences::default();
    let stored = Analyzers::rebuild(&definitions, limits, Differences::ANY).unwrap();
    let error = stored.check_files().err();
    let cause = error.map(|error| {
        assert_eq!(
            error.reason,
            "the files that the analyzers of the index read are missing or have changed"
        );
        error.detail.unwrap().caused_by.unwrap().reason
    });
    assert_eq!(cause.as_deref(), refused);
    let expected = if refused.is_none() { "it" } else { "the" };
    assert_eq!(words(&stored, "a", "the"), [expected]);
}

/// What no file causes is an error of its own.
#[test]
fn an_index_that_exists_with_a_wrong_definition() {
    let definitions = definitions(&[("filter.f.type", json!("zz"))]);
    let error = Analyzers::rebuild(&definitions, Differences::default(), Differences::ANY);
    assert_eq!(
        error.unwrap_err().reason,
        "Unknown filter type [zz] for [f]"
    );
}

/// Multiplexers from `m0` to `m{last}`, each of which has the next one `times` times.
fn in_each_other(last: usize, times: usize) -> Vec<(String, Value)> {
    let mut settings = vec![
        ("analyzer.x.tokenizer".to_owned(), json!("standard")),
        ("analyzer.x.filter".to_owned(), json!("m0")),
    ];
    for at in 0..=last {
        let next = if at < last {
            format!("m{}", at + 1)
        } else {
            "reverse".to_owned()
        };
        settings.push((format!("filter.m{at}.type"), json!("multiplexer")));
        settings.push((format!("filter.m{at}.filters"), json!(vec![next; times])));
    }
    settings
}

/// OpenSearch follows the names until its process ends.
#[rstest]
#[case::itself(&[("filter.m0.filters", json!(["lowercase, m0"]))], 0, 1, "Token filter [m0] refers to itself: [m0] -> [m0]")]
#[case::each_other(&[("filter.m2.filters", json!("m1"))], 2, 1, "Token filter [m1] refers to itself: [m0] -> [m1] -> [m2] -> [m1]")]
#[case::too_deep(&[], 20, 1, "Token filter [m20] is in more than [20] others")]
#[case::very_deep(&[], 5000, 1, "Token filter [m20] is in more than [20] others")]
#[case::too_many(&[], 18, 2, "Token filter [m10] has more than [1000] filters in it")]
fn filters_in_each_other(
    #[case] settings: &[(&str, Value)],
    #[case] last: usize,
    #[case] times: usize,
    #[case] expected: &str,
) {
    let mut all = in_each_other(last, times);
    all.extend(
        settings
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone())),
    );
    let all: Vec<(&str, Value)> = all
        .iter()
        .map(|(key, value)| (key.as_str(), value.clone()))
        .collect();
    let error = build(&all).unwrap_err();
    let shown = format!("{:?}", error.detail);
    assert!(shown.contains(&format!("[x] {expected}\"")), "{shown}");
}

#[test]
fn a_condition_in_itself() {
    let error = build(&[
        ("analyzer.x.tokenizer", json!("standard")),
        ("analyzer.x.filter", json!("c")),
        ("filter.c.type", json!("condition")),
        ("filter.c.script.source", json!("true")),
        ("filter.c.filter", json!(["lowercase", "m"])),
        ("filter.m.type", json!("multiplexer")),
        ("filter.m.filters", json!("c")),
    ]);
    let shown = format!("{:?}", error.unwrap_err().detail);
    let expected = "[x] Token filter [c] refers to itself: [c] -> [m] -> [c]";
    assert!(shown.contains(expected), "{shown}");
}

#[test]
fn as_many_filters_in_each_other_as_may_be() {
    for (last, times) in [(19, 1), (0, 1000), (7, 2)] {
        let settings = in_each_other(last, times);
        let settings: Vec<(&str, Value)> = settings
            .iter()
            .map(|(key, value)| (key.as_str(), value.clone()))
            .collect();
        let analyzers = build(&settings).unwrap();
        assert!(words(&analyzers, "x", "ab").contains(&"ab".to_owned()));
    }
}
