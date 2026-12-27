use rstest::rstest;

use super::Tallies;
use crate::search::nested::ScoreMode;

#[rstest]
#[case(ScoreMode::None, 1.0)]
#[case(ScoreMode::Sum, 7.0)]
#[case(ScoreMode::Min, 0.5)]
#[case(ScoreMode::Max, 4.0)]
#[case(ScoreMode::Avg, 1.75)]
fn several_scores_make_one(#[case] mode: ScoreMode, #[case] expected: f32) {
    let mut tallies = Tallies::new(mode);
    tallies.grow(2);
    for score in [2.0, 0.5, 4.0, 0.5] {
        tallies.add(1, Some(score));
    }

    let score = tallies.score(1, &(4..=4)).unwrap();
    assert!((score - expected).abs() < f32::EPSILON);
    assert_eq!(tallies.score(1, &(1..=3)), None);
    assert_eq!(tallies.score(1, &(5..=9)), None);
    assert_eq!(tallies.score(0, &(1..=9)), None);
}

/// A search whose documents come in blocks makes room again and again.
#[test]
fn room_for_more_ids_keeps_what_is_there() {
    let mut tallies = Tallies::new(ScoreMode::Max);
    tallies.grow(1);
    tallies.add(0, Some(-3.0));
    tallies.grow(3);
    tallies.add(2, Some(-2.0));

    let scores = [0, 1, 2, 3].map(|number| tallies.score(number, &(1..=1)));
    assert_eq!(scores, [Some(-3.0), None, Some(-2.0), None]);
}
