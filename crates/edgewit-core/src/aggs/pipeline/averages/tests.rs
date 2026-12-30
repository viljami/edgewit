use rstest::rstest;

use super::*;

/// The values of 18 buckets, one of them without.
const VALUES: [f64; 18] = [
    3.0,
    5.0,
    9.0,
    4.0,
    6.0,
    11.0,
    5.0,
    f64::NAN,
    8.0,
    13.0,
    7.0,
    9.0,
    15.0,
    8.0,
    11.0,
    17.0,
    0.0,
    2.0,
];

fn values() -> Vec<Option<f64>> {
    let value = |value: f64| (!value.is_nan()).then_some(value);
    VALUES.into_iter().map(value).collect()
}

const HOLT: Model = Model::Holt {
    alpha: 0.5,
    beta: 0.7,
};

fn season(period: i32, multiplies: bool, pads: bool) -> Model {
    Model::HoltWinters(Season {
        alpha: 0.3,
        beta: 0.1,
        gamma: 0.3,
        period,
        multiplies,
        pads,
    })
}

fn asked(model: Model, window: usize, predict: usize) -> MovingAvg {
    MovingAvg {
        model,
        window,
        predict,
        fits: false,
    }
}

/// What OpenSearch 3.10.1 shows in the last buckets, and in those it adds.
#[rstest]
#[case::holt(asked(HOLT, 3, 4), &[13.775, 8.05], &[2.275, -3.8675, -10.01, -16.1525])]
#[case::added(asked(season(3, false, false), 6, 0), &[11.210_158_494_6, 8.730_851_947_9], &[])]
#[case::multiplied(
    asked(season(3, true, true), 7, 5),
    &[8.524_237_268_9, 7.231_806_026_9],
    &[8.290_676_280_9, 2.816_566_144_1, 3.478_969_441_4, 6.431_329_891_7, 2.133_859_280_1]
)]
#[case::ewma(asked(Model::Ewma { alpha: 1.0 }, 5, 2), &[17.0, 0.0], &[2.0, 2.0])]
#[case::simple(asked(Model::Simple, 2, 2), &[14.0, 8.5], &[1.0, 1.0])]
#[case::linear(asked(Model::Linear, 1, 2), &[8.5, 0.0], &[1.0, 1.0])]
fn a_model_tells_what_is_next(
    #[case] asked: MovingAvg,
    #[case] last: &[f64],
    #[case] coming: &[f64],
) {
    let found = asked.run(&values()).unwrap();
    let before: Vec<f64> = found.before[16..].iter().map(|one| one.unwrap()).collect();
    for (found, expected) in [(before, last), (found.coming, coming)] {
        assert_eq!(found.len(), expected.len());
        for (found, expected) in found.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-9, "{found} is not {expected}");
        }
    }
    assert_eq!(found.last, Some(17));
}

#[rstest]
#[case::any(Model::Simple, 1)]
#[case::two_seasons(season(3, false, false), 6)]
fn a_model_needs_values(#[case] model: Model, #[case] first: usize) {
    let found = asked(model, 9, 0).run(&values()).unwrap();
    assert_eq!(found.before.iter().position(Option::is_some), Some(first));
    assert_eq!(found.before[7], None);
}

#[test]
fn nothing_follows_from_no_values() {
    let found = asked(HOLT, 5, 2).run(&[None, Some(f64::NAN)]).unwrap();
    assert_eq!((found.before, found.last), (vec![None, None], None));
    assert!(found.coming.len() == 2 && found.coming.iter().all(|one| one.is_nan()));
}

#[rstest]
#[case::short(
    9,
    ErrorKind::IllegalArgumentException,
    "Holt-Winters aggregation requires at least (2 * period == 2 * 9 == 18) data-points to function.  Only [17] were provided."
)]
#[case::none(0, ErrorKind::ArithmeticException, "/ by zero")]
#[case::negative(-1, ErrorKind::ArrayIndexOutOfBoundsException, "Index -1 out of bounds for length 1")]
fn a_season_has_to_fit(#[case] period: i32, #[case] kind: ErrorKind, #[case] why: &str) {
    let error = asked(season(period, false, false), 60, 1)
        .run(&values())
        .unwrap_err();
    assert_eq!((error.kind, error.reason.as_str()), (kind, why));
}

/// How far `model` is off when the first nine values foretell the next.
fn off(model: Model, values: &[f64]) -> f64 {
    let foretold = model.forecast(&values[..9], 9).unwrap();
    let off = values[9..].iter().zip(foretold);
    off.map(|(is, was)| (is - was).abs()).sum()
}

#[rstest]
#[case::ewma(Model::Ewma { alpha: 0.0 })]
#[case::holt(HOLT)]
#[case::holt_winters(season(3, false, false))]
fn numbers_are_fitted_to_the_values(#[case] model: Model) {
    let values: Vec<f64> = (0..18_i32)
        .map(|at| f64::from(at) + 3.0 * f64::from(at % 3))
        .collect();
    let fitting = MovingAvg {
        fits: true,
        ..asked(model, 9, 0)
    };
    let fitted = fitting.fitted(&values).unwrap();
    assert!(off(fitted, &values) < off(model, &values));
    assert_eq!(fitting.fitted(&values).unwrap(), fitted);
    assert_eq!(fitting.fitted(&values[1..]).unwrap(), model);
}

#[test]
fn every_number_of_a_model_changes() {
    let mut random = Random(0);
    let mut changed = [0; 3];
    for _ in 0..60 {
        let Model::HoltWinters(new) = season(3, true, true).neighbor(&mut random) else {
            panic!("another model");
        };
        let numbers = [(new.alpha, 0.3), (new.beta, 0.1), (new.gamma, 0.3)];
        for (count, (new, old)) in changed.iter_mut().zip(numbers) {
            assert!((0.0..1.0).contains(&new));
            *count += u32::from((new - old).abs() > 1e-9);
        }
    }
    assert_eq!(changed.iter().sum::<u32>(), 60);
    assert!(changed.iter().all(|count| *count > 10), "{changed:?}");
}
