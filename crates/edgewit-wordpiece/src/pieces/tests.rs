//! The longest pieces, and where they are.

use rstest::rstest;

use super::*;

const KNOWN: [&str; 7] = ["over", "-he", "-heat", "-ed", "é", "-é", "-over"];

#[rstest]
#[case::nothing("", Some(vec![]))]
#[case::whole("over", Some(vec![(0..4, 0)]))]
#[case::longest_first("overheated", Some(vec![(0..4, 0), (4..8, 2), (8..10, 3)]))]
#[case::several_bytes("éé", Some(vec![(0..2, 4), (2..4, 5)]))]
#[case::unknown_end("overx", None)]
#[case::only_inside("heat", None)]
#[case::at_the_limit("overoverhe", Some(vec![(0..4, 0), (4..8, 6), (8..10, 1)]))]
#[case::over_the_limit("overoverhed", None)]
fn a_word_is_cut_into_the_longest_pieces(
    #[case] word: &str,
    #[case] pieces: Option<Vec<(Range<usize>, usize)>>,
) {
    let find = |piece: &str| KNOWN.iter().position(|known| *known == piece);
    assert_eq!(cut(word, "-", 10, find), pieces);
}
