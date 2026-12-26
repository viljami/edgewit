//! Texts in pieces, as OpenSearch 3.10.1 answers `_analyze` with `bert-uncased`.

use rstest::rstest;

use super::*;

#[rstest]
#[case::nothing("", &[])]
#[case::only_spaces(" \t\n ", &[])]
#[case::parts_of_words(
    "Hello, embeddings playing!",
    &[("hello", 0, 5), (",", 5, 6), ("em", 7, 9), ("##bed", 9, 12), ("##ding", 12, 16), ("##s", 16, 17),
      ("playing", 18, 25), ("!", 25, 26)]
)]
#[case::accents("Über naïve", &[("uber", 0, 5), ("naive", 6, 12)])]
#[case::accents_apart("u\u{308}ber", &[("uber", 0, 6)])]
#[case::ideographs("日本", &[("日", 0, 3), ("本", 3, 6)])]
#[case::between_letters("a日b", &[("a", 0, 1), ("日", 1, 4), ("b", 4, 5)])]
#[case::unknown("a 😀 b", &[("a", 0, 1), ("[UNK]", 2, 6), ("b", 7, 8)])]
#[case::control_characters("he\u{0}l\u{200b}lo", &[("hello", 0, 9)])]
#[case::other_spaces("a\u{a0}b\tc\rd", &[("a", 0, 1), ("b", 3, 4), ("c", 5, 6), ("d", 7, 8)])]
#[case::marks("hello[SEP]world [sep]", &[
    ("hello", 0, 5), ("[SEP]", 5, 10), ("world", 10, 15), ("[", 16, 17), ("sep", 17, 20), ("]", 20, 21)
])]
fn a_text_is_cut_into_pieces_with_their_places(
    #[case] text: &str,
    #[case] expected: &[(&str, usize, usize)],
) {
    let found: Vec<_> = pieces(text)
        .iter()
        .map(|piece| (piece.text, piece.place.start, piece.place.end))
        .collect();
    assert_eq!(found, expected);
}

#[test]
fn a_word_of_more_than_a_hundred_characters_is_unknown() {
    assert!(
        pieces(&"a".repeat(100))
            .iter()
            .all(|piece| piece.text != UNKNOWN)
    );
    let long: Vec<_> = pieces(&"a".repeat(101))
        .iter()
        .map(|piece| piece.text)
        .collect();
    assert_eq!(long, [UNKNOWN]);
}

#[test]
fn a_rare_piece_weighs_more() {
    let weights: Vec<_> = pieces("hello running the")
        .iter()
        .map(|piece| piece.weight.to_bits())
        .collect();
    assert_eq!(weights[..2], [0x40de_021a, 0x40a4_c4a1]);
    assert!(f32::from_bits(weights[2]) < 1.0);
    assert_eq!(PIECES.len(), 30_522);
}
