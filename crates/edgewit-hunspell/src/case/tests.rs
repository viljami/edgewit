use rstest::rstest;

use super::{Case, units};

#[rstest]
#[case("WORD", Case::Upper)]
#[case("W", Case::Upper)]
#[case("W-1", Case::Upper)]
#[case("4WD", Case::Upper)]
#[case("Word", Case::Title)]
#[case("W1a", Case::Title)]
#[case("4wd", Case::Other)]
#[case("WoRd", Case::Mixed)]
#[case("wORD", Case::Mixed)]
#[case("4Wd", Case::Mixed)]
#[case("word", Case::Other)]
#[case("42", Case::Other)]
#[case("", Case::Other)]
fn how_words_are_written(#[case] word: &str, #[case] case: Case) {
    assert_eq!(Case::of(&units(word)), case);
}
