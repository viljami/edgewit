use rstest::rstest;

use super::*;

/// A forest that learnt `rows`.
fn learnt(rows: &[[f32; 2]]) -> Forest {
    let mut forest = Forest::new(&Plan {
        size: 2,
        step: 2,
        trees: 50,
        sample: 256,
        decay: 0.001,
        first: 1.0,
        ready_after: 0,
        seed: 7,
    });
    for row in rows {
        forest.update(row, false);
    }
    forest
}

/// Rows on a spiral, with the third there four times.
fn spiral() -> Vec<[f32; 2]> {
    let on = |at: f32| [at * at.sin(), at * at.cos()];
    let mut rows: Vec<[f32; 2]> = (1..40_u8).map(|at| on(f32::from(at) / 4.0)).collect();
    rows.extend([rows[2]; 3]);
    rows
}

/// The parts of a score add up to it, for points that the trees have as for others. The sides
/// of a box are kept as `f32`, which leaves a little difference.
#[rstest]
#[case::points_that_the_trees_have(spiral())]
#[case::points_in_between(vec![[0.1, 0.2], [-3.0, 1.0], [4.0, -4.0]])]
#[case::points_far_away(vec![[90.0, 0.0], [0.0, -90.0], [70.0, 70.0]])]
fn the_blame_adds_up_to_the_score(#[case] points: Vec<[f32; 2]>) {
    let forest = learnt(&spiral());
    for point in points {
        let (score, blame) = (forest.score(&point), forest.blame(&point).sum());
        assert!(score > 0.0, "{point:?}");
        assert!(
            (score - blame).abs() < 1e-6 * score,
            "{blame} is not {score} for {point:?}"
        );
    }
}
