use rstest::rstest;

use super::Tally;
use crate::search::nested::ScoreMode;

#[rstest]
#[case(ScoreMode::None, 1.0)]
#[case(ScoreMode::Sum, 7.0)]
#[case(ScoreMode::Min, 0.5)]
#[case(ScoreMode::Max, 4.0)]
#[case(ScoreMode::Avg, 1.75)]
fn several_scores_make_one(#[case] mode: ScoreMode, #[case] expected: f32) {
    let mut tally = Tally::default();
    for score in [2.0, 0.5, 4.0, 0.5] {
        tally.add(score);
    }

    assert_eq!(tally.count, 4);
    assert!((tally.score(mode) - expected).abs() < f32::EPSILON);
}
