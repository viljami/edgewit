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
            kind: "word",
            length,
            keyword: false,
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

/// A pair is where its first word is, and covers both in the text.
#[test]
fn a_pair_covers_both_words() {
    let pairs = pairs(&tokens(&[("a", 3, 2), ("b", 5, 1), ("c", 7, 1)]), 8);
    let places: Vec<_> = pairs
        .iter()
        .map(|pair| (pair.position, pair.start, pair.end, pair.length))
        .collect();
    assert_eq!(places, [(3, 0, 11, 1), (5, 10, 21, 1)]);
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

/// Characters are counted, not bytes.
#[test]
fn starts_end_between_characters() {
    let starts = Kept::Starts { min: 1, max: 2 }.of(tokens(&[("äö€", 0, 1)]), 1);
    let texts: Vec<&str> = starts.iter().map(|start| start.text.as_str()).collect();
    assert_eq!(texts, ["ä", "äö"]);
}
