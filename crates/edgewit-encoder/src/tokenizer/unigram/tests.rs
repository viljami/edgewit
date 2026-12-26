//! The likeliest pieces.

use rstest::rstest;

use super::*;

fn unigram(pieces: &[(&str, f64)]) -> Unigram {
    let vocab = pieces
        .iter()
        .map(|(piece, score)| ((*piece).to_owned(), *score));
    let written = Written {
        vocab: vocab.collect(),
        unk_id: Some(0),
        byte_fallback: false,
    };
    written.read().unwrap()
}

#[rstest]
#[case::nothing("", &[])]
#[case::one_long_piece("abc", &[4])]
#[case::two_likelier_ones("ab", &[1, 2])]
#[case::longest_of_equals("cd", &[7])]
#[case::unknown_together("xéx", &[0])]
#[case::unknown_between("axéa", &[1, 0, 1])]
#[case::several_bytes("東a", &[8, 1])]
fn a_word_is_cut_into_the_likeliest_pieces(#[case] word: &str, #[case] ids: &[u32]) {
    let pieces = unigram(&[
        ("<unk>", 0.0),
        ("a", -1.0),
        ("b", -1.0),
        ("ab", -3.0),
        ("abc", -2.0),
        ("c", -2.0),
        ("d", -2.0),
        ("cd", -4.0),
        ("東", -5.0),
    ]);
    assert_eq!(pieces.cut(word), ids);
}

#[test]
fn an_unknown_character_is_worse_than_any_piece() {
    let pieces = unigram(&[("<unk>", 0.0), ("ab", -11.0), ("a", -2.0)]);
    assert_eq!(pieces.cut("ab"), [1]);
    let pieces = unigram(&[("<unk>", 0.0), ("ab", -25.0), ("a", -2.0)]);
    assert_eq!(pieces.cut("ab"), [1], "-25 is better than -2 and -35");
}

#[rstest]
#[case::no_unknown(None, false)]
#[case::bytes(Some(0), true)]
fn other_vocabularies_are_refused(#[case] unk_id: Option<usize>, #[case] byte_fallback: bool) {
    let written = Written {
        vocab: vec![("a".to_owned(), 0.0)],
        unk_id,
        byte_fallback,
    };
    assert!(written.read().is_none());
}
