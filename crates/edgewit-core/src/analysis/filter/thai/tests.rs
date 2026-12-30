//! What `ๆ` repeats, where, and how much of it. Texts of the whole analyzer are in the compat tests (`analyze_thai.rs`).

use rstest::rstest;

use crate::analysis::{
    budget::Budget,
    filter::{Filter, growth::Size},
    token::{Reads, Tokens},
    tokenizer::Tokenizer,
};

/// The words of `text` after the filter, each with the text it stands for and its position.
fn repeated(text: &str, mut budget: Budget) -> Vec<(String, &str, u32)> {
    let list = Tokenizer::Whitespace(255).tokenize(text, &mut budget);
    let mut tokens = Tokens {
        text,
        end: 0,
        list,
        end_offset: text.len(),
        reads: Reads::Token,
        flat: false,
        budget,
        refused: None,
        cut: false,
    };
    Filter::RepeatThai.apply(&mut tokens);
    let place = |token: &crate::analysis::token::Token| &text[token.start..token.end];
    let found = tokens.list.iter();
    found
        .map(|token| (token.text.clone(), place(token), token.position))
        .collect()
}

#[rstest]
#[case::in_the_word("มากๆๆ x", &[("มาก", "มาก", 0), ("มาก", "ๆ", 1), ("มาก", "ๆ", 2), ("x", "x", 3)])]
#[case::after_the_word("มาก ๆๆ x", &[("มาก", "มาก", 0), ("มาก", "ๆ", 1), ("มาก", "ๆ", 2), ("x", "x", 3)])]
#[case::twice("มาก ๆ ๆ", &[("มาก", "มาก", 0), ("มาก", "ๆ", 1), ("มาก", "ๆ", 2)])]
#[case::the_last_word("ก ขๆ ๆ", &[("ก", "ก", 0), ("ข", "ข", 1), ("ข", "ๆ", 2), ("ข", "ๆ", 3)])]
#[case::before_any_word("ๆ ก", &[("ก", "ก", 0)])]
#[case::inside_a_word("กๆก", &[("กๆก", "กๆก", 0)])]
fn words(#[case] text: &str, #[case] expected: &[(&str, &str, u32)]) {
    let found = repeated(text, Budget::default());
    let found: Vec<(&str, &str, u32)> = found
        .iter()
        .map(|(word, place, position)| (word.as_str(), *place, *position))
        .collect();

    assert_eq!(found, expected);
}

/// It stops when the budget is spent, and never makes more than it says.
#[test]
fn repeats_no_more_than_the_budget() {
    let mut budget = Budget::default();
    while budget.spend(crate::analysis::budget::MAX_BYTES / 64) {}

    assert_eq!(repeated("มากๆๆๆ", budget).len(), 1);

    let text = format!("กขคฆง{}", "ๆ".repeat(50));
    let found = repeated(&text, Budget::default());
    let (most, spends) = Filter::RepeatThai.grows(Size {
        count: 1,
        bytes: 165,
        longest: 165,
    });
    assert!(spends);
    assert_eq!((found.len(), most.count), (51, 1 + 165 / 3));
    assert!(most.bytes >= found.iter().map(|(word, ..)| word.len()).sum());
}
