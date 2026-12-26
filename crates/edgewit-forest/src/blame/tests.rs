use super::*;

fn blame(sides: &[(f64, f64)]) -> Blame {
    let mut blame = Blame::none(sides.len());
    blame.set(|dimension| sides[dimension]);
    blame
}

#[test]
fn every_side_of_every_dimension_is_filled() {
    let mut filled = Blame::none(2);
    filled.fill(0.5);
    assert_eq!(filled, blame(&[(0.5, 0.5), (0.5, 0.5)]));
}

#[test]
fn a_score_is_shared_as_before_when_it_changes() {
    let mut scaled = blame(&[(1.0, 0.0), (0.0, 3.0)]);
    scaled.scale_to(2.0);
    assert_eq!(scaled, blame(&[(0.5, 0.0), (0.0, 1.5)]));
}

#[test]
fn nothing_to_share_stays_nothing() {
    let mut scaled = Blame::none(1);
    scaled.scale_to(2.0);
    assert_eq!(scaled, Blame::none(1));
}

#[test]
fn the_distance_counts_both_sides_from_a_dimension_on() {
    let (one, other) = (
        blame(&[(9.0, 9.0), (1.0, 2.0), (0.0, 1.0)]),
        blame(&[(0.0, 0.0), (0.5, 1.0), (2.0, 1.0)]),
    );
    assert!((one.distance(&other, 1) - 3.5).abs() < 1e-12);
}
