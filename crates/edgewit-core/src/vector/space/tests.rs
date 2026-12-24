//! Distances and scores, checked against their formulas worked out one number at a time.

use num_traits::AsPrimitive;
use rstest::rstest;

use super::{Probe, Space};
use crate::vector::DataType;

/// `length` whole numbers from -5 to 5, which `seed` shuffles.
fn numbers(length: usize, seed: usize) -> Vec<f32> {
    let of = |n: usize| -> f32 { ((n * seed + 3) % 11).as_() };
    (0..length).map(|n| of(n) - 5.0).collect()
}

/// Lengths around the number of lanes: none, some and all of the numbers are left over.
#[rstest]
fn a_distance_is_that_of_its_formula(#[values(1, 15, 16, 17, 33, 48)] length: usize) {
    let (a, b) = (numbers(length, 7), numbers(length, 4));
    let pairs = || a.iter().zip(&b);
    let product: f32 = pairs().map(|(a, b)| a * b).sum();
    let length_of = |v: &[f32]| v.iter().map(|n| n * n).sum::<f32>().sqrt();

    let distance = |space| Probe::new(space, a.clone()).distance(&b);

    let spaces = [Space::L2, Space::L1, Space::Linf, Space::InnerProduct];
    assert_eq!(
        spaces.map(distance).to_vec(),
        vec![
            pairs().map(|(a, b)| (a - b).powi(2)).sum(),
            pairs().map(|(a, b)| (a - b).abs()).sum(),
            pairs().map(|(a, b)| (a - b).abs()).fold(0.0, f32::max),
            -product,
        ]
    );
    let cosine = 1.0 - product / (length_of(&a) * length_of(&b));
    assert!((distance(Space::Cosine) - cosine).abs() < 1e-6);
}

#[test]
fn the_same_direction_is_never_nearer_than_none() {
    let probe = Probe::new(Space::Cosine, vec![0.1, 0.7, 0.3]);

    assert!(probe.distance(&[0.3, 2.1, 0.9]) >= 0.0);
    let opposite = Probe::new(Space::Cosine, vec![1.0, 0.0]).distance(&[-2.0, 0.0]);
    assert_eq!(vec![opposite], [2.0]);
}

#[test]
fn hamming_counts_the_bits_that_differ() {
    let probe = Probe::new(Space::Hamming, vec![7.0, -1.0, 0.0]);

    let distances = vec![
        probe.distance(&[7.0, -1.0, 0.0]),
        probe.distance(&[0.0, 0.0, -128.0]),
    ];
    assert_eq!(distances, [0.0, 12.0]);
}

#[rstest]
#[case::l2(Space::L2, 3.0, 0.25)]
#[case::l1(Space::L1, 1.0, 0.5)]
#[case::linf(Space::Linf, 1.0, 0.5)]
#[case::hamming(Space::Hamming, 7.0, 0.125)]
#[case::cosine(Space::Cosine, 0.5, 0.75)]
#[case::opposite(Space::Cosine, 2.0, 0.0)]
#[case::product_above_zero(Space::InnerProduct, -3.0, 4.0)]
#[case::product_below_zero(Space::InnerProduct, 3.0, 0.25)]
#[case::no_product(Space::InnerProduct, 0.0, 1.0)]
fn a_score_and_its_distance_make_each_other(
    #[case] space: Space,
    #[case] distance: f32,
    #[case] score: f32,
) {
    let made = vec![space.score(distance), space.distance_of(score)];
    assert_eq!(made, [score, distance]);
}

#[test]
fn a_space_is_named_in_any_case() {
    assert_eq!(
        Space::ALL.map(|space| Space::named(space.name())),
        Space::ALL.map(Some)
    );
    assert_eq!(Space::named("CosineSimil"), Some(Space::Cosine));
    assert_eq!(Space::named("cosine"), None);
}

#[test]
fn bits_alone_are_measured_by_hamming() {
    for space in Space::ALL {
        let is_hamming = space == Space::Hamming;
        assert_eq!(space.measures(DataType::Binary), is_hamming);
        assert_eq!(space.measures(DataType::Byte), !is_hamming);
    }
    assert_eq!(Space::default_of(DataType::Binary), Space::Hamming);
    assert_eq!(Space::default_of(DataType::HalfFloat), Space::L2);
}
