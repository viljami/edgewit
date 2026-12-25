//! `hunspell` with dictionaries in a folder of the tests.

use std::sync::Arc;

use rstest::rstest;
use serde_json::json;

use crate::analysis::{
    definitions::Definitions, dictionaries::tests::folder, differences::Differences,
    registry::Analyzers,
};

fn definitions(locale: &str) -> Definitions {
    let mut definitions = Definitions::default();
    definitions.set("filter.it.type", &json!("hunspell"));
    definitions.set("filter.it.locale", &json!(locale));
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!(["it"]));
    definitions
}

fn analyzers(locale: &str, given: Differences) -> Result<Arc<Analyzers>, String> {
    folder();
    Analyzers::build(&definitions(locale), given).map_err(|error| error.reason)
}

/// The words are counted, and those that have no stem too.
#[test]
fn a_word_has_64_stems_at_most() {
    let analyzers = analyzers("large", Differences::default()).unwrap();
    let analyzer = analyzers.analyzer("a").unwrap();
    assert!(analyzer.stacks());
    let tokens = analyzer.analyze("a b");
    let stems: Vec<_> = (0..64).map(|n| format!("s{n:03}")).collect();
    let found: Vec<_> = tokens.iter().map(|token| token.text.as_str()).collect();
    assert_eq!(found[..64], stems);
    assert_eq!(found[64..], ["b"]);
    assert!(tokens[..64].iter().all(|token| token.position == 0));
    assert_eq!(tokens[64].position, 1);
}

/// 100,000 stems of 3,000 letters are more than one text may take, though the text is short.
#[rstest]
#[case::few(1000, false)]
#[case::many(100_000, true)]
fn stems_take_from_the_budget(#[case] words: usize, #[case] refused: bool) {
    let analyzers = analyzers("long", Differences::default()).unwrap();
    let analyzer = analyzers.analyzer("a").unwrap();
    assert_eq!(analyzer.too_long(&"a ".repeat(words)).is_some(), refused);
}

/// An index that exists keeps an analyzer whose dictionary is gone, without stems, and says so when it is opened.
#[test]
fn a_dictionary_that_is_gone() {
    let reason = "Failed to load hunspell dictionary for locale: gone";
    assert_eq!(analyzers("gone", Differences::ANY).unwrap_err(), reason);
    let limits = Differences::default();
    let stored = Analyzers::rebuild(&definitions("gone"), limits, Differences::ANY).unwrap();
    let cause = stored.check_files().unwrap_err().detail.unwrap().caused_by;
    assert_eq!(cause.unwrap().reason, reason);
    let tokens = stored.analyzer("a").unwrap().analyze("a b");
    assert_eq!(tokens.len(), 2);
}

/// An updateable filter is for searches only.
#[rstest]
#[case(
    true,
    Some("analyzer [a] contains filters [it] that are not allowed to run in index time mode.")
)]
#[case(false, None)]
fn updateable_filters(#[case] updateable: bool, #[case] refused: Option<&str>) {
    folder();
    let mut definitions = Definitions::default();
    let filter = json!({"type": "hunspell", "locale": "long", "updateable": updateable});
    for (key, value) in filter.as_object().unwrap() {
        definitions.set(&format!("filter.it.{key}"), value);
    }
    definitions.set("analyzer.a.tokenizer", &json!("whitespace"));
    definitions.set("analyzer.a.filter", &json!(["it"]));
    let analyzers = Analyzers::build(&definitions, Differences::default()).unwrap();
    let analyzer = analyzers.analyzer("a").unwrap();
    let error = analyzer.check_mode("index time").err();
    assert_eq!(error.map(|error| error.reason).as_deref(), refused);
}
