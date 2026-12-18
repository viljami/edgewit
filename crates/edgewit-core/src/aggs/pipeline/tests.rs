use super::{Kind, Model, run};

#[test]
fn derivative_starts_at_the_second_bucket_and_carries_gaps() {
    assert_eq!(
        run(
            &Kind::Derivative { unit: None },
            &[1.0, 4.0, f64::NAN, 10.0]
        )
        .iter()
        .map(|v| v.map(|v| if v.is_nan() { -1.0 } else { v }))
        .collect::<Vec<_>>(),
        [None, Some(3.0), Some(-1.0), Some(-1.0)]
    );
}

#[test]
fn cumulative_sum_adds_finite_values() {
    assert_eq!(
        run(&Kind::CumulativeSum, &[1.0, 0.0, 2.5]),
        [Some(1.0), Some(1.0), Some(3.5)]
    );
}

#[test]
fn moving_avg_averages_the_buckets_before_each_one() {
    let simple = Kind::MovingAvg {
        model: Model::Simple,
        window: 2,
    };
    assert_eq!(
        run(&simple, &[2.0, 4.0, f64::NAN, 6.0, 8.0]),
        [None, Some(2.0), None, Some(3.0), Some(5.0)]
    );
    let linear = Kind::MovingAvg {
        model: Model::Linear,
        window: 5,
    };
    assert_eq!(run(&linear, &[3.0, 6.0, 0.0])[2], Some(3.75));
    let ewma = Kind::MovingAvg {
        model: Model::Ewma { alpha: 0.5 },
        window: 5,
    };
    assert_eq!(run(&ewma, &[2.0, 4.0, 0.0])[2], Some(3.0));
}
