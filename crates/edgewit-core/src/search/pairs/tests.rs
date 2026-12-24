use rstest::rstest;
use serde_json::json;

use super::*;

fn mappings() -> Mappings {
    Mappings::parse(&json!({"properties": {
        "p": {"type": "text", "index_phrases": true},
        "t": {"type": "text"},
    }}))
    .unwrap()
}

fn words(positions: &[u32]) -> Vec<Token> {
    let analyzer = crate::analysis::Analyzer::standard();
    let words = analyzer.analyze("a b c").into_iter().zip(positions);
    words
        .map(|(word, &position)| Token { position, ..word })
        .collect()
}

#[rstest]
#[case::two("p", 0, &[0, 1], 2, Some(vec!["a b"]))]
#[case::three("p", 0, &[0, 1, 2], 3, Some(vec!["a b", "b c"]))]
#[case::a_word_missing_at_the_end("p", 0, &[0, 1], 3, Some(vec!["a b", "b _"]))]
#[case::one("p", 0, &[0], 1, None)]
#[case::a_word_missing_first("p", 0, &[1, 2], 3, None)]
#[case::a_word_missing_between("p", 0, &[0, 2], 3, None)]
#[case::loose("p", 1, &[0, 1], 2, None)]
#[case::another_field("t", 0, &[0, 1], 2, None)]
fn a_phrase_reads_pairs(
    #[case] field: &str,
    #[case] slop: u32,
    #[case] positions: &[u32],
    #[case] end: u32,
    #[case] expected: Option<Vec<&str>>,
) {
    let found = of_words(&mappings(), (field, slop), &words(positions), end);
    let found = found.map(|(path, pairs)| {
        assert_eq!(path, "p._index_phrase");
        pairs.into_iter().map(|pair| pair.text).collect::<Vec<_>>()
    });
    let expected = expected.map(|pairs| pairs.into_iter().map(str::to_owned).collect::<Vec<_>>());
    assert_eq!(found, expected);
}

fn places(max_expansions: Option<usize>) -> Places {
    let place = |words: &[&str], position| Place {
        words: words.iter().map(|&word| word.to_owned()).collect(),
        position,
    };
    Places {
        field: "p".to_owned(),
        places: vec![place(&["a", "x"], 0), place(&["b", "y"], 1)],
        max_expansions,
        slop: 0,
        boost: 1.0,
    }
}

#[test]
fn several_words_at_a_place_make_every_pair() {
    let (path, pairs) = of_places(&mappings(), &places(None)).unwrap();
    assert_eq!(path, "p._index_phrase");
    assert_eq!(pairs.len(), 1);
    assert_eq!(pairs[0].position, 0);
    assert_eq!(pairs[0].words, ["a b", "a y", "x b", "x y"]);
}

/// The last word is only a start.
#[test]
fn a_start_reads_no_pairs() {
    assert!(of_places(&mappings(), &places(Some(50))).is_none());
}
