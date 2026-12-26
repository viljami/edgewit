use rstest::rstest;

use super::{Kind, Prune};

/// The tokens that weigh much, then the others.
fn split(kind: Kind, ratio: f32, tokens: &[(char, f32)]) -> (String, String) {
    let prune = Prune::new(kind, ratio).unwrap();
    let (heavy, light) = prune.split(tokens.to_vec()).unwrap();
    let names = |tokens: Vec<(char, f32)>| tokens.into_iter().map(|(name, _)| name).collect();
    (names(heavy), names(light))
}

#[rstest]
#[case::none(Kind::None, 0.5, "abcd", "")]
#[case::the_heaviest(Kind::TopK, 1.0, "b", "dca")]
#[case::the_three_heaviest(Kind::TopK, 3.0, "bdc", "a")]
#[case::more_than_there_are(Kind::TopK, 9.0, "bdca", "")]
#[case::half_of_the_sum(Kind::AlphaMass, 0.5, "b", "dca")]
#[case::less_than_the_first(Kind::AlphaMass, 0.39, "", "bdca")]
#[case::most_of_the_sum(Kind::AlphaMass, 0.95, "bdc", "a")]
#[case::half_of_the_heaviest(Kind::MaxRatio, 0.5, "bcd", "a")]
#[case::near_the_heaviest(Kind::MaxRatio, 0.76, "b", "acd")]
#[case::at_least_1(Kind::AbsValue, 1.0, "abcd", "")]
#[case::above_1(Kind::AbsValue, 1.01, "bcd", "a")]
fn tokens_are_split(
    #[case] kind: Kind,
    #[case] ratio: f32,
    #[case] heavy: &str,
    #[case] light: &str,
) {
    let tokens = [('a', 1.0), ('b', 4.0), ('c', 2.0), ('d', 3.0)];
    assert_eq!(
        split(kind, ratio, &tokens),
        (heavy.to_owned(), light.to_owned())
    );
}

#[rstest]
#[case::zero(0.0)]
#[case::negative(-1.0)]
fn every_token_weighs_something(#[case] weight: f32) {
    let prune = Prune::new(Kind::None, 0.0).unwrap();
    let refused = prune.split(vec![('a', 1.0), ('b', weight)]).unwrap_err();
    assert_eq!(refused.reason, "Pruned values must be positive");
}

#[rstest]
#[case::no_ratio(Kind::AbsValue, 0.0, true)]
#[case::a_ratio(Kind::AbsValue, 0.1, false)]
fn a_ratio_of_0_changes_no_search(#[case] kind: Kind, #[case] ratio: f32, #[case] idle: bool) {
    assert_eq!(Prune::new(kind, ratio).unwrap().is_idle(), idle);
}
