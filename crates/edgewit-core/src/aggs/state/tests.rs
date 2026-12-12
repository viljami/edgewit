use super::*;

#[test]
fn kahan_sums_keep_the_lost_low_bits() {
    let mut sum = Kahan::default();
    for x in [1e16, 1.0, 1.0, -1e16] {
        sum.add(x);
    }
    assert_eq!(sum.value.to_bits(), 2.0_f64.to_bits());
}
