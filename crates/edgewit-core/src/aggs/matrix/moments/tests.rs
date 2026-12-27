use rstest::rstest;

use super::Moments;

const ROWS: [[f64; 3]; 9] = [
    [1.5, 3.0, -4.0],
    [2.25, 7.0, 10.0],
    [4.5, 2.0, 0.5],
    [4.0, 8.0, 3.0],
    [-6.0, 1.0, 2.0],
    [0.25, 9.0, 7.0],
    [12.0, 5.0, -1.0],
    [3.0, 5.5, 6.0],
    [8.0, -2.0, 1.0],
];

fn of(rows: &[[f64; 3]]) -> Moments {
    let mut moments = Moments::default();
    for row in rows {
        moments.add(row);
    }
    moments
}

fn near(found: f64, wanted: f64) {
    let apart = (found - wanted).abs();
    assert!(apart <= 1e-9 * wanted.abs().max(1.0), "{found} {wanted}");
}

/// Two shards with as many rows, or not, come to what one has with all of them.
#[rstest]
#[case(1)]
#[case(3)]
#[case(4)]
#[case(7)]
fn parts_add_up_to_the_whole(#[case] first: usize) {
    let whole = of(&ROWS);
    let mut merged = of(&ROWS[..first]);
    merged.merge(&of(&ROWS[first..]));
    assert_eq!(merged.count, 9);
    // The sums are read again by the next merge.
    let mut again = of(&ROWS[..2]);
    again.merge(&of(&ROWS[2..first.max(3)]));
    again.merge(&of(&ROWS[first.max(3)..]));
    for merged in [merged, again] {
        for one in 0..3 {
            let (found, wanted) = (merged.spread(one), whole.spread(one));
            near(found.mean, wanted.mean);
            near(found.variance, wanted.variance);
            near(found.skewness, wanted.skewness);
            near(found.kurtosis, wanted.kurtosis);
            for other in 0..3 {
                near(merged.covariance(one, other), whole.covariance(one, other));
            }
        }
    }
}

/// Five numbers for each field, and one for each two of them.
#[test]
fn the_size_counts_fields_and_pairs() {
    assert_eq!([0, 1, 2, 4].map(Moments::size), [0, 40, 88, 208]);
}
