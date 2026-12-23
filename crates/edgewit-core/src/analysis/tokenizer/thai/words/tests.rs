//! What splitting does with text that the dictionary has no words for. Texts whose words are OpenSearch's too are in the
//! compat tests (`analyze_thai.rs`).

use rstest::rstest;

use super::split;

#[rstest]
#[case::unknown("ฌฌฌ", "ฌฌฌ")]
#[case::unknown_before_a_word("ฌฌแมว", "ฌฌ|แมว")]
#[case::unknown_between_words("แมวฌฌแมว", "แมว|ฌฌ|แมว")]
#[case::unknown_after_a_word("แมวฌ", "แมว|ฌ")]
#[case::longest_when_nothing_follows("ค้นหา", "ค้นหา")]
#[case::shorter_when_the_rest_needs_it("เธออ่าน", "เธอ|อ่าน")]
#[case::mark_after_a_word("แมว\u{E49}", "แมว\u{E49}")]
#[case::only_a_mark("\u{E49}", "\u{E49}")]
#[case::nothing("", "")]
fn words(#[case] run: &str, #[case] expected: &str) {
    let words: Vec<&str> = split(run)
        .into_iter()
        .map(|(start, end)| &run[start..end])
        .collect();

    assert_eq!(words.join("|"), expected);
}

/// A long text without spaces is one run. Words that lead nowhere are not looked at twice, so this takes no time.
#[test]
fn long_run() {
    let run = format!("{}ฌ", "กกก".repeat(20_000));

    assert_eq!(split(&run).last(), Some(&(run.len() - 3, run.len())));
}

/// Every word of the dictionary is found, in a list that is sorted as the trie needs it.
#[test]
fn dictionary_is_sorted() {
    let words: Vec<&str> = include_str!("../words.txt").lines().collect();

    assert_eq!(words.len(), 26_383);
    assert!(words.is_sorted());
    assert_eq!(split(words[words.len() - 1]).len(), 1);
}
