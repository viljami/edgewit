use super::*;

#[test]
fn best_score_wins_and_others_add_by_tie_breaker() {
    assert_eq!(combine(2.0, 3.0, 0.0).to_bits(), 2.0_f32.to_bits());
    assert_eq!(combine(2.0, 3.0, 0.5).to_bits(), 3.5_f32.to_bits());
    // `most_fields` (tie breaker 1): the sum, rounded once.
    assert_eq!(
        combine(0.1, f64::from(0.2_f32), 1.0).to_bits(),
        f32_of(f64::from(0.1_f32) + f64::from(0.2_f32)).to_bits()
    );
}
