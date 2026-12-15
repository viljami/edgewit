use super::*;

#[test]
fn kahan_sums_keep_the_lost_low_bits() {
    let mut sum = Kahan::default();
    for x in [1e16, 1.0, 1.0, -1e16] {
        sum.add(x);
    }
    assert_eq!(sum.value.to_bits(), 2.0_f64.to_bits());
}

#[test]
fn a_whole_sum_adds_whole_numbers_exactly() {
    let mut whole = Kahan::default();
    whole.add(12.0);
    assert!(whole.exact_whole());
    let mut fraction = Kahan::default();
    fraction.add(0.5);
    assert!(!fraction.exact_whole());
    let mut huge = Kahan::default();
    huge.add(9.1e15);
    assert!(!huge.exact_whole());
}

#[test]
fn whole_numbers_summed_at_once_match_one_at_a_time() {
    let values: Vec<i64> = (0..5000).map(|n| (n * 7919) % 100_003 - 40_000).collect();
    let mut stepwise = Kahan::default();
    for &x in &values {
        stepwise.add(to_f64(x));
    }
    let mut whole = Kahan::default();
    assert!(whole.exact_whole());
    whole.value += to_f64(values.iter().sum::<i64>());
    assert_eq!(whole, stepwise);
}
