//! The rules one by one. Whole words are in the compat tests (`analyze_thai.rs`).

use rstest::rstest;

use super::normalize;

#[rstest]
#[case::zero_width("ก\u{200B}ข\u{200C}ค", "กขค")]
#[case::mark_without_a_letter("\u{E49}\u{E31}\u{E4D}\u{E4E}ก", "ก")]
#[case::two_e("เเก", "แก")]
#[case::three_e("เเเ", "แเ")]
#[case::e_after_a_letter("กเ", "กเ")]
#[case::two_tones_before_a_vowel_mark("ก\u{E48}\u{E49}\u{E34}", "ก\u{E34}\u{E49}")]
#[case::am("ก\u{E4D}า", "กำ")]
#[case::am_after_a_tone("ก\u{E49}\u{E4D}า", "ก้ำ")]
#[case::am_around_a_tone("ก\u{E4D}\u{E49}า", "ก้ำ")]
#[case::am_around_no_tone("ก\u{E4D}\u{E4C}า", "ก\u{E4D}\u{E4C}า")]
#[case::long_vowel("กๅ", "กา")]
#[case::long_vowel_of_its_own("ฤๅ ฦๅ", "ฤๅ ฦๅ")]
#[case::tone_before_a_vowel_mark("ก\u{E48}\u{E34}", "ก\u{E34}\u{E48}")]
#[case::silent_before_a_vowel_mark("ก\u{E4C}\u{E34}", "ก\u{E34}\u{E4C}")]
#[case::tone_after_a_vowel("กะ\u{E48}", "ก\u{E48}ะ")]
#[case::silent_after_a_vowel("กะ\u{E4C}", "กะ\u{E4C}")]
#[case::tone_and_two_vowel_marks("ก\u{E48}\u{E34}\u{E31}", "ก\u{E34}\u{E31}\u{E48}")]
#[case::doubled("กะะ\u{E47}\u{E47}", "กะ\u{E47}")]
#[case::doubled_letter("กก", "กก")]
#[case::two_tones("ก\u{E48}\u{E49}", "ก\u{E49}")]
#[case::three_tones("ก\u{E48}\u{E49}\u{E48}", "ก\u{E48}")]
#[case::nothing("", "")]
fn spelling(#[case] word: &str, #[case] expected: &str) {
    assert_eq!(normalize(word), expected);
}

/// Every tone mark passes every vowel mark after it, one place in each round. A text of only marks does not go on until
/// they are in order.
#[test]
fn many_marks_take_a_bounded_time() {
    let word = format!("ก{}", "\u{E48}\u{E49}\u{E34}".repeat(100_000));

    assert!(normalize(&word).len() < word.len());
}
