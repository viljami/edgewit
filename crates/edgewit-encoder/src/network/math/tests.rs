//! The curves, against the exact functions.

use ndarray::{Array1, array};
use rstest::rstest;

use super::*;

#[test]
fn the_power_of_e_is_exact_to_a_ten_millionth() {
    for step in -8_700_i16..=8_800 {
        let x = f32::from(step) / 100.0;
        let exact = f64::from(x).exp();
        let far = (f64::from(exp(x)) / exact - 1.0).abs();
        assert!(far < 1.5e-7, "e^{x} is {far} away");
    }
    assert!(exp(-1000.0) < 1e-37 && exp(1000.0).is_finite());
}

/// Values of `torch.nn.functional`.
#[rstest]
#[case::gelu(Activation::Gelu, [-0.045_500_26, -0.158_655_25, 0.0, 0.345_731_23, 1.954_499_7, 9.0])]
#[case::faster_gelu(Activation::GeluTanh, [-0.045_402_29, -0.158_808_01, 0.0, 0.345_714, 1.954_597_7, 9.0])]
#[case::relu(Activation::Relu, [0.0, 0.0, 0.0, 0.5, 2.0, 9.0])]
fn numbers_are_bent(#[case] activation: Activation, #[case] expected: [f32; 6]) {
    let mut numbers = array![[-2.0, -1.0, 0.0, 0.5, 2.0, 9.0]];
    bend(&mut numbers, activation);
    for (number, expected) in numbers.iter().zip(expected) {
        assert!(
            (number - expected).abs() < 1e-6,
            "{number} is not {expected}"
        );
    }
}

#[test]
fn shares_are_one_together() {
    let mut row: Array1<f32> = array![1000.0, 1000.0 + 3.0_f32.ln(), f32::MIN];
    softmax(row.view_mut());
    let far = (&row - &array![0.25, 0.75, 0.0]).mapv(f32::abs).sum();
    assert!(far < 1e-4, "{row}");
}

#[test]
fn sizes_become_fractions() {
    assert!((fraction(12) - 12.0).abs() < f32::EPSILON);
}
