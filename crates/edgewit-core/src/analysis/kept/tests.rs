use rstest::rstest;

use super::*;

/// Words at their positions, `length` positions long.
fn tokens(words: &[(&str, u32, u32)]) -> Vec<Token> {
    let words = words.iter().zip(0..);
    words
        .map(|(&(text, position, length), at)| Token {
            text: text.to_owned(),
            position,
            start: at * 10,
            end: at * 10 + text.len(),
            length,
            ..Token::default()
        })
        .collect()
}

/// As Lucene's `FixedShingleFilter` of two words with the filler `_` joins them.
#[rstest]
#[case::neighbours(&[("a", 0, 1), ("b", 1, 1), ("c", 2, 1)], 3, &["a b", "b c"])]
#[case::one(&[("a", 0, 1)], 1, &[])]
#[case::nothing(&[], 0, &[])]
#[case::nothing_but_gaps(&[], 3, &[])]
#[case::over_a_gap(&[("a", 0, 1), ("b", 2, 1)], 3, &["a _"])]
#[case::before_a_gap_at_the_end(&[("a", 0, 1), ("b", 1, 1)], 3, &["a b", "b _"])]
#[case::one_before_a_gap(&[("a", 0, 1)], 2, &["a _"])]
#[case::after_a_gap(&[("a", 1, 1), ("b", 2, 1)], 3, &["a b"])]
#[case::synonyms(&[("a", 0, 1), ("A", 0, 1), ("b", 1, 1), ("B", 1, 1), ("c", 2, 1)], 3, &["a b", "a B", "A b", "A B", "b c", "B c"])]
#[case::a_long_one(&[("ab", 0, 2), ("a", 0, 1), ("b", 1, 1), ("c", 2, 1)], 3, &["ab c", "a b", "b c"])]
fn neighbours_are_joined(
    #[case] words: &[(&str, u32, u32)],
    #[case] end: u32,
    #[case] expected: &[&str],
) {
    let pairs = pairs(&tokens(words), end);
    let texts: Vec<&str> = pairs.iter().map(|pair| pair.text.as_str()).collect();
    assert_eq!(texts, expected);
}

/// A pair is where its first word is, and covers both in the text, or the one before a gap.
#[test]
fn a_pair_covers_both_words() {
    let pairs = pairs(&tokens(&[("a", 3, 1), ("b", 4, 1), ("c", 6, 1)]), 7);
    let places: Vec<_> = pairs
        .iter()
        .map(|pair| (pair.position, pair.start, pair.end, pair.length))
        .collect();
    assert_eq!(places, [(3, 0, 11, 1), (4, 10, 11, 1)]);
}

#[rstest]
#[case::in_between(2, 3, &["qu", "qui"])]
#[case::from_one(1, 2, &["q", "qu"])]
#[case::the_whole_word(4, 9, &["quiz"])]
#[case::too_short(5, 9, &[])]
fn starts_are_of_each_length(#[case] min: usize, #[case] max: usize, #[case] expected: &[&str]) {
    let starts = Kept::Starts { min, max }.of(tokens(&[("quiz", 4, 1)]), 5);
    let texts: Vec<&str> = starts.iter().map(|start| start.text.as_str()).collect();
    assert_eq!(texts, expected);
    assert!(starts.iter().all(|start| start.position == 4));
}

/// The index has each start once for each place of a word, however often the word counts.
#[test]
fn a_start_counts_once() {
    let mut word = tokens(&[("quiz", 0, 1)]);
    word[0].frequency = 3;
    let starts = Kept::Starts { min: 1, max: 2 }.of(word, 1);
    assert!(starts.iter().all(|start| start.frequency == 1));
}

/// Characters are counted, not bytes.
#[test]
fn starts_end_between_characters() {
    let starts = Kept::Starts { min: 1, max: 2 }.of(tokens(&[("äö€", 0, 1)]), 1);
    let texts: Vec<&str> = starts.iter().map(|start| start.text.as_str()).collect();
    assert_eq!(texts, ["ä", "äö"]);
}

/// As Lucene's `FixedShingleFilter` joins three words, with nothing for those that are missing.
#[rstest]
#[case::neighbours(&[("a", 0, 1), ("b", 1, 1), ("c", 2, 1), ("d", 3, 1)], 4, &["a b c", "b c d"])]
#[case::too_few(&[("a", 0, 1), ("b", 1, 1)], 2, &[])]
#[case::over_a_gap(&[("a", 0, 1), ("b", 2, 1), ("c", 3, 1)], 4, &["a  b"])]
#[case::over_a_wide_gap(&[("a", 0, 1), ("b", 9, 1)], 10, &["a  "])]
#[case::a_gap_at_the_end(&[("a", 0, 1), ("b", 1, 1)], 4, &["a b ", "b  "])]
#[case::synonyms(&[("a", 0, 1), ("b", 1, 1), ("B", 1, 1), ("c", 2, 1)], 3, &["a b c", "a B c"])]
#[case::a_long_one(&[("abc", 0, 3), ("a", 0, 1), ("b", 1, 1), ("c", 2, 1), ("d", 3, 1), ("e", 4, 1)], 5, &["abc d e", "a b c", "b c d", "c d e"])]
fn runs_are_of_three_words(
    #[case] words: &[(&str, u32, u32)],
    #[case] end: u32,
    #[case] expected: &[&str],
) {
    let runs = Kept::Shingles(3).of(tokens(words), end);
    let texts: Vec<&str> = runs.iter().map(|run| run.text.as_str()).collect();
    assert_eq!(texts, expected);
}

/// The last words of a text start runs of their own.
#[test]
fn runs_start_at_each_word() {
    let runs = Kept::ShingleStarts(2).of(tokens(&[("ab", 0, 1), ("c", 1, 1)]), 2);
    let texts: Vec<_> = runs
        .iter()
        .map(|run| (run.text.as_str(), run.position, run.kind))
        .collect();
    let expected = ["a", "ab", "ab ", "ab c"].map(|text| (text, 0, "shingle"));
    let last = ["c", "c "].map(|text| (text, 1, "shingle"));
    assert_eq!(texts, [&expected[..], &last[..]].concat());
}

#[rstest]
#[case::of_the_longest_start(LONGEST, LONGEST, LONGEST)]
#[case::longer(LONGEST + 5, LONGEST + 1, LONGEST + 5)]
fn a_long_run_is_there_whole(#[case] length: usize, #[case] count: usize, #[case] last: usize) {
    let word = "é".repeat(length);
    let runs = Kept::ShingleStarts(1).of(tokens(&[(&word, 0, 1)]), 1);
    let lengths: Vec<usize> = runs.iter().map(|run| run.text.chars().count()).collect();
    assert_eq!((lengths.len(), lengths.last()), (count, Some(&last)));
}

/// Many synonyms at many places make more runs than a node can hold.
#[test]
fn the_runs_from_one_word_are_limited() {
    let words: Vec<(&str, u32, u32)> = (0..4).flat_map(|at| [("a", at, 1); 20]).collect();
    let runs = Kept::Shingles(4).of(tokens(&words), 4);
    assert_eq!(runs.len(), 20 * MOST);
}
