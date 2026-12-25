use rstest::rstest;

use super::*;

const SHOWN: Filter = Filter {
    max_num_terms: 25,
    min_term_freq: 0,
    max_term_freq: i32::MAX,
    min_doc_freq: 0,
    max_doc_freq: i32::MAX,
    min_word_length: 0,
    max_word_length: 0,
};

/// The best of a word for each character of `given`, which stands there as often as it is repeated.
fn best(filter: Filter, given: &[(&str, usize)], with_word: impl Fn(&str) -> u64) -> Vec<String> {
    let place = Place {
        position: 0,
        start: 0,
        end: 0,
        times: 1,
        payload: None,
    };
    let words = given
        .iter()
        .map(|(word, times)| ((*word).to_owned(), vec![place.clone(); *times]))
        .collect();
    let best = filter
        .best(&words, Some(9), |word| Ok(with_word(word)))
        .unwrap();
    best.into_keys().collect()
}

#[test]
fn all_words_count_unless_said_otherwise() {
    assert_eq!(Filter::default(), SHOWN);
}

#[rstest]
#[case::all(SHOWN, &["a", "bbb", "🦊"])]
#[case::one(Filter { max_num_terms: 1, ..SHOWN }, &["bbb"])]
#[case::often(Filter { min_term_freq: 2, ..SHOWN }, &["bbb"])]
#[case::as_often(Filter { min_term_freq: 3, ..SHOWN }, &["bbb"])]
#[case::seldom(Filter { max_term_freq: 1, ..SHOWN }, &["a", "🦊"])]
#[case::long(Filter { min_word_length: 2, ..SHOWN }, &["bbb", "🦊"])]
#[case::short(Filter { max_word_length: 1, ..SHOWN }, &["a"])]
#[case::as_short(Filter { max_word_length: 2, ..SHOWN }, &["a", "🦊"])]
#[case::common(Filter { min_doc_freq: 2, ..SHOWN }, &["a"])]
#[case::rare(Filter { max_doc_freq: 1, ..SHOWN }, &["bbb", "🦊"])]
fn a_filter_leaves_words_out(#[case] filter: Filter, #[case] expected: &[&str]) {
    let given = [("a", 1), ("bbb", 3), ("🦊", 1)];

    // The index lacks the fox, which counts as one document.
    let found = best(filter, &given, |word| match word {
        "a" => 2,
        "bbb" => 1,
        _ => 0,
    });

    assert_eq!(found, expected);
}

#[test]
fn a_word_with_the_same_score_does_not_take_a_place() {
    let filter = Filter {
        max_num_terms: 2,
        ..SHOWN
    };

    assert_eq!(
        best(filter, &[("a", 1), ("b", 1), ("c", 1)], |_| 1),
        ["a", "b"]
    );
    assert_eq!(
        best(filter, &[("a", 1), ("b", 2), ("c", 2)], |_| 1),
        ["b", "c"]
    );
}

/// `b` counts 5 times and is in 9 of 99 documents, `a` counts once and is in one.
#[test]
fn a_word_counts_as_often_as_its_text_says() {
    let word = |times| {
        vec![Place {
            position: 0,
            start: 0,
            end: 0,
            times,
            payload: None,
        }]
    };
    let words = BTreeMap::from([("a".to_owned(), word(1)), ("b".to_owned(), word(5))]);
    let documents = |word: &str| Ok(if word == "a" { 1 } else { 9 });

    let found = SHOWN.best(&words, Some(99), documents).unwrap();

    assert_eq!(found["a"].to_bits(), idf(1, 99).to_bits());
    assert_eq!(found["b"].to_bits(), (5.0 * idf(9, 99)).to_bits());
}

#[test]
fn a_score_is_how_often_times_how_rare() {
    assert!((idf(1, 4) - 1.916_290_8).abs() < f32::EPSILON);
    assert!((idf(1, 1) - 1.0).abs() < f32::EPSILON);
}
