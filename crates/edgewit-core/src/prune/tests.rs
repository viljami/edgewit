//! What is kept of a text's words. The errors are those of OpenSearch 3.10.1.

use rstest::rstest;

use super::*;

fn words(words: &[(&str, f32)]) -> Words {
    let words = words.iter();
    words
        .map(|(word, weight)| ((*word).to_owned(), *weight))
        .collect()
}

#[rstest]
#[case::all(Kind::None, 0.0, "abcd", "")]
#[case::two(Kind::TopK, 2.0, "cb", "da")]
#[case::more_than_there_are(Kind::TopK, 9.0, "cbda", "")]
#[case::half_of_the_strongest(Kind::MaxRatio, 0.5, "bc", "ad")]
#[case::those_that_weigh_one(Kind::AbsValue, 1.0, "bcd", "a")]
// 4 + 2 of 7.5 are 80 %.
#[case::most_of_the_sum(Kind::AlphaMass, 0.8, "cb", "da")]
#[case::a_little_less_of_the_sum(Kind::AlphaMass, 0.79, "c", "bda")]
fn the_words_that_say_enough_are_kept(
    #[case] kind: Kind,
    #[case] ratio: f32,
    #[case] kept: &str,
    #[case] others: &str,
) {
    let all = words(&[("a", 0.5), ("b", 2.0), ("c", 4.0), ("d", 1.0)]);
    let split = Prune::new(kind, ratio).unwrap().split(all).unwrap();
    let names = |words: Words| words.into_iter().map(|(word, _)| word).collect::<String>();
    assert_eq!(
        (names(split.0), names(split.1)),
        (kept.to_owned(), others.to_owned())
    );
}

#[rstest]
#[case::no_word(Kind::TopK, 0.0, false)]
#[case::one_word(Kind::TopK, 1.0, true)]
#[case::half_a_word(Kind::TopK, 1.5, false)]
#[case::less_than_no_share(Kind::MaxRatio, -0.1, false)]
#[case::no_share(Kind::MaxRatio, 0.0, true)]
#[case::the_strongest_only(Kind::MaxRatio, 1.0, false)]
#[case::the_whole_sum(Kind::AlphaMass, 1.0, false)]
#[case::any_weight(Kind::AbsValue, 0.0, true)]
#[case::a_large_weight(Kind::AbsValue, 9.5, true)]
#[case::less_than_nothing(Kind::AbsValue, -1.0, false)]
fn a_ratio_fits_its_kind(#[case] kind: Kind, #[case] ratio: f32, #[case] is_right: bool) {
    assert_eq!(Prune::new(kind, ratio).is_ok(), is_right);
}

#[rstest]
#[case::empty("", Some(Kind::None))]
#[case::none("none", Some(Kind::None))]
#[case::top_k("top_k", Some(Kind::TopK))]
#[case::alpha_mass("alpha_mass", Some(Kind::AlphaMass))]
#[case::max_ratio("max_ratio", Some(Kind::MaxRatio))]
#[case::abs_value("abs_value", Some(Kind::AbsValue))]
#[case::capitals("Top_K", None)]
fn kinds_have_names(#[case] name: &str, #[case] kind: Option<Kind>) {
    assert_eq!(Kind::named(name).ok(), kind);
}

#[test]
fn a_wrong_ratio_is_refused_with_what_it_must_be() {
    assert_eq!(
        Prune::new(Kind::TopK, 1.5).unwrap_err().reason,
        "Illegal prune_ratio 1.500000 for prune_type: top_k. prune_ratio should be positive integer."
    );
    assert_eq!(
        Kind::named("x").unwrap_err().reason,
        "Unknown prune type: x"
    );
}

#[test]
fn a_word_that_says_nothing_is_refused() {
    let refused = Prune::NONE.split(words(&[("a", 0.0)])).unwrap_err();
    assert_eq!(refused.reason, "Pruned values must be positive");
}
