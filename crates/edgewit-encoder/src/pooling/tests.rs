//! One vector of several.

use ndarray::array;
use rstest::rstest;

use super::*;

#[rstest]
#[case::mean(Pooling::Mean, [3.0, 1.0])]
#[case::root(Pooling::MeanSqrtLen, [6.0, 2.0])]
#[case::max(Pooling::Max, [9.0, 8.0])]
#[case::weighted(Pooling::WeightedMean, [4.1, -0.8])]
#[case::first(Pooling::Cls, [1.0, 8.0])]
#[case::last(Pooling::LastToken, [9.0, -4.0])]
fn each_way_makes_one_vector(#[case] pooling: Pooling, #[case] expected: [f32; 2]) {
    let vectors = array![[1.0, 8.0], [2.0, 0.0], [0.0, 0.0], [9.0, -4.0]];
    let vector = pooling.apply(&vectors);
    assert!(
        (&vector - &Array1::from_iter(expected))
            .iter()
            .all(|x| x.abs() < 1e-6),
        "{vector}"
    );
}

#[rstest]
#[case::mean(
    "_1 = torch.sum(x, 1)\nreturn torch.div(_1, torch.clamp(m, 1e-09))",
    Pooling::Mean
)]
#[case::root(
    "_1 = torch.sum(x, 1)\nreturn torch.div(_1, torch.sqrt(m))",
    Pooling::MeanSqrtLen
)]
#[case::max(
    "torch.masked_fill_(x, m, -1e+09)\nreturn torch.max(x, 1)",
    Pooling::Max
)]
#[case::first("return torch.select(torch.slice(x), 1, 0)", Pooling::Cls)]
fn the_code_of_a_script_says_which_way(#[case] code: &str, #[case] pooling: Pooling) {
    assert_eq!(Pooling::of_code(code), pooling);
}

#[test]
fn a_vector_becomes_as_long_as_one() {
    assert_eq!(unit(array![3.0, -4.0]), array![0.6, -0.8]);
    assert_eq!(unit(array![0.0, 0.0]), array![0.0, 0.0]);
}
