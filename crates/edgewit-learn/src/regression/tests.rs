use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    Fault,
    algorithm::{Algorithm, Parameters, Trained},
    frame::Frame,
};

/// What `model` says about `rows` when the request has no parameters.
fn asked(model: &Trained, rows: &Frame) -> Frame {
    let none = Parameters::read(model.algorithm(), None).unwrap();
    model.predict(rows, &none).unwrap()
}

const ROWS: [(f64, f64, f64, &str); 7] = [
    (1.5, 2.0, 3.1, "a"),
    (2.5, 1.0, 4.9, "a"),
    (3.0, 4.5, 9.2, "b"),
    (4.25, 3.0, 9.9, "b"),
    (5.5, 0.5, 10.4, "c"),
    (6.0, 7.0, 18.8, "c"),
    (7.5, 2.25, 17.1, "c"),
];

fn frame(row: impl Fn(&(f64, f64, f64, &str)) -> Value) -> Frame {
    let rows: Vec<Value> = ROWS.iter().map(row).collect();
    Frame::of_documents(&rows).unwrap()
}

/// The rows with the number `y`, which grows with both columns.
fn numbers() -> Frame {
    frame(|(z, b, y, _)| json!({"z": z, "b": b, "y": y}))
}

fn labels() -> Frame {
    frame(|(z, b, _, l)| json!({"z": z, "b": b, "l": l}))
}

fn train(algorithm: Algorithm, given: &Value, frame: &Frame) -> Result<Trained, Fault> {
    Parameters::read(algorithm, Some(given))?.train(frame, &|| true)
}

fn values(answer: &Frame) -> Vec<Value> {
    let shown = answer.show();
    let rows = shown["rows"].as_array().unwrap().iter();
    rows.map(|row| row["values"][0]["value"].clone()).collect()
}

/// What the library of OpenSearch, Tribuo 4.2.1, learned from the same rows: the rule, the momentum, the rows in a step, the
/// objective, and then what the model says about two of the rows, or the labels of all of them and the scores of the third.
const TRIBUO: &str = include_str!("tests/tribuo.txt");

fn is_near(found: f64, expected: &str) -> bool {
    let expected: f64 = expected.parse().unwrap();
    (found - expected).abs() <= 1e-9 * expected.abs().max(1.0)
}

fn given(line: &[&str], objectives: &[&str], epochs: i32) -> Value {
    let ahead = line[1] == "NESTEROV";
    let momentum: f64 = line[2].parse().unwrap();
    let batch: i32 = line[3].parse().unwrap();
    let objective: usize = line[4].parse().unwrap();
    json!({
        "optimiser": if ahead { "SIMPLE_SGD" } else { line[1] },
        "momentum_type": if ahead { "nesterov" } else { "standard" },
        "momentum_factor": momentum, "batch_size": batch, "epochs": epochs,
        "objective": objectives[objective],
    })
}

#[test]
fn numbers_are_foretold_as_tribuo_does() {
    let lines = TRIBUO
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>());
    let mut count = 0;
    for line in lines.filter(|line| line[0] == "lin") {
        let mut given = given(&line, &["squared_loss", "absolute_loss", "huber"], 50);
        given["target"] = json!("y");
        let model = train(Algorithm::LinearRegression, &given, &numbers());
        count += 1;
        if line[5] == "NaN" {
            assert!(model.is_err(), "{line:?}");
            continue;
        }
        let model = model.unwrap_or_else(|fault| panic!("{line:?}: {fault:?}"));
        let said = values(&asked(&model, &numbers()));
        for (at, expected) in [(0, line[5]), (5, line[6])] {
            let found = said[at].as_f64().unwrap();
            assert!(is_near(found, expected), "{line:?}: {found}");
        }
    }
    assert_eq!(count, 96);
}

#[test]
fn labels_are_foretold_as_tribuo_does() {
    let lines = TRIBUO
        .lines()
        .map(|line| line.split(' ').collect::<Vec<_>>());
    let mut count = 0;
    for line in lines.filter(|line| line[0] == "log") {
        let mut given = given(&line, &["logmulticlass", "hinge"], 5);
        given["target"] = json!("l");
        let model = train(Algorithm::LogisticRegression, &given, &labels()).unwrap();
        let rows = labels().without(1).unwrap().0;
        let said = values(&asked(&model, &rows));
        let said: String = said.iter().map(|label| label.as_str().unwrap()).collect();
        assert_eq!(said, line[5], "{line:?}");
        let Trained::Logistic(model) = model else {
            panic!("{model:?}")
        };
        let table = rows.numbers().unwrap();
        let mut scores = model.weights.say(&table).unwrap().swap_remove(2);
        if line[4] == "0" {
            scores = super::shares(&scores);
        }
        for (found, expected) in scores.iter().zip(&line[6..]) {
            assert!(is_near(*found, expected), "{line:?}: {scores:?}");
        }
        count += 1;
    }
    assert_eq!(count, 64);
}

#[test]
fn the_answer_has_the_name_of_the_target() {
    let given = json!({"target": "y"});
    let model = train(Algorithm::LinearRegression, &given, &numbers()).unwrap();
    let said = asked(&model, &numbers());
    assert_eq!(said.columns, [("y".to_owned(), "DOUBLE")]);
    let model = train(
        Algorithm::LogisticRegression,
        &json!({"target": "l"}),
        &labels(),
    )
    .unwrap();
    let rows = Frame::of_documents(&[json!({"z": 1.0, "b": 1.0})]).unwrap();
    let said = asked(&model, &rows);
    assert_eq!(said.columns, [("result".to_owned(), "STRING")]);
    assert_eq!(said.rows.len(), 1);
}

#[rstest]
#[case::none(json!({}), "Empty target when generating dataset from data frame.")]
#[case::empty(json!({"target": ""}), "Empty target when generating dataset from data frame.")]
#[case::unknown(json!({"target": "x"}), "No matched target when generating dataset from data frame.")]
fn a_target_is_needed(
    #[values(Algorithm::LinearRegression, Algorithm::LogisticRegression)] algorithm: Algorithm,
    #[case] given: Value,
    #[case] reason: &str,
) {
    assert_eq!(
        train(algorithm, &given, &numbers()).unwrap_err().reason,
        reason
    );
}

#[rstest]
#[case::rate(json!({"learning_rate": -0.1}), "Learning rate should not be negative.")]
#[case::momentum(json!({"momentum_factor": -0.1}), "MomentumFactor should not be negative.")]
#[case::epsilon(json!({"epsilon": -0.1}), "Epsilon should not be negative.")]
#[case::beta1_low(json!({"beta1": 0}), "Beta1 should be in an open interval (0,1).")]
#[case::beta1_high(json!({"beta1": 1}), "Beta1 should be in an open interval (0,1).")]
#[case::beta2(json!({"beta2": 1.5}), "Beta2 should be in an open interval (0,1).")]
#[case::decay(json!({"decay_rate": -1}), "DecayRate should not be negative.")]
#[case::epochs(json!({"epochs": -1}), "Epochs should not be negative.")]
#[case::epochs_over_the_cap(json!({"epochs": 100_001}), "Epochs should not be over 100000.")]
#[case::batch(json!({"batch_size": -1}), "MiniBatchSize should not be negative.")]
#[case::empty_batch(json!({"batch_size": 0}), "MiniBatchSize should not be 0.")]
#[case::logging(json!({"logging_interval": -2}), "Invalid Logging intervals")]
fn numbers_have_limits(#[case] given: Value, #[case] cause: &str) {
    let fault = train(Algorithm::LinearRegression, &given, &numbers()).unwrap_err();
    assert_eq!(fault.reason, "Unsupported algorithm: LINEAR_REGRESSION");
    assert_eq!(fault.cause, Some(cause));
}

#[test]
fn numbers_on_the_edge_are_taken() {
    let given = json!({"target": "y", "learning_rate": 0, "momentum_factor": 0, "epsilon": 0, "beta1": 0.5,
        "beta2": 0.5, "decay_rate": 0, "epochs": 0, "logging_interval": -1, "seed": -7});
    let model = train(Algorithm::LinearRegression, &given, &numbers()).unwrap();
    assert_eq!(values(&asked(&model, &numbers())), vec![json!(0.0); 7]);
}

/// Epochs right at the cap are still taken; only more than the cap is refused.
#[test]
fn the_most_epochs_are_taken() {
    let given = json!({"target": "y", "epochs": 100_000});
    train(Algorithm::LinearRegression, &given, &numbers()).unwrap();
}

const PARAMS: &str = "No enum constant org.opensearch.ml.common.input.parameter.regression";

#[rstest]
#[case::objective(json!({"objective": "zz"}), "LinearRegressionParams.ObjectiveType.ZZ")]
#[case::of_the_other(json!({"objective": "hinge"}), "LinearRegressionParams.ObjectiveType.HINGE")]
#[case::optimiser(json!({"optimiser": "sgd"}), "LinearRegressionParams.OptimizerType.SGD")]
#[case::momentum(json!({"momentum_type": "none"}), "LinearRegressionParams.MomentumType.NONE")]
fn an_unknown_choice_is_refused(#[case] given: Value, #[case] name: &str) {
    let fault = Parameters::read(Algorithm::LinearRegression, Some(&given)).unwrap_err();
    assert_eq!(fault.reason, format!("{PARAMS}.{name}"));
}

#[rstest]
#[case::text(json!({"learning_rate": "0.1"}), "Double value passed as String")]
#[case::seed(json!({"seed": "1"}), "Long value passed as String")]
#[case::part_of_a_seed(json!({"seed": 1.5}), "1.5 cannot be converted to Long without data loss")]
#[case::huge_seed(
    json!({"seed": 18_446_744_073_709_551_615_u64}),
    "Numeric value (18446744073709551615) out of range of long"
)]
#[case::no_seed(
    json!({"seed": null}),
    "Current token (VALUE_NULL) not numeric, cannot use numeric value accessors"
)]
#[case::flag(
    json!({"epsilon": true}),
    "Current token (VALUE_BOOLEAN) not numeric, cannot use numeric value accessors"
)]
fn a_parameter_has_its_type(#[case] given: Value, #[case] reason: &str) {
    let fault = Parameters::read(Algorithm::LogisticRegression, Some(&given)).unwrap_err();
    assert_eq!(fault.reason, reason);
}

#[test]
fn another_seed_is_another_order() {
    let model = |seed: i64| {
        let given = json!({"target": "y", "seed": seed, "epochs": 1});
        train(Algorithm::LinearRegression, &given, &numbers()).unwrap()
    };
    assert_ne!(model(1), model(2));
    assert_eq!(model(1), model(1));
}

#[test]
fn weights_that_run_away_are_refused() {
    let given =
        json!({"target": "y", "optimiser": "simple_sgd", "learning_rate": 10, "epochs": 1000});
    let fault = train(Algorithm::LinearRegression, &given, &numbers()).unwrap_err();
    assert!(
        fault
            .reason
            .starts_with("The weights grew beyond all numbers"),
        "{}",
        fault.reason
    );
}

#[test]
fn work_that_nobody_waits_for_stops() {
    let looks = std::cell::Cell::new(0);
    let wanted = || {
        looks.set(looks.get() + 1);
        looks.get() < 3
    };
    let given = json!({"target": "y"});
    let parameters = Parameters::read(Algorithm::LinearRegression, Some(&given)).unwrap();
    parameters.train(&numbers(), &wanted).unwrap();
    assert_eq!(looks.get(), 3);
}

#[rstest]
#[case::whole(json!(3))]
#[case::number(json!(3.0))]
#[case::flag(json!(true))]
fn a_label_is_a_text(#[case] label: Value) {
    let frame = Frame::of_documents(&[json!({"a": 1.5, "l": label})]).unwrap();
    let given = json!({"target": "l"});
    let fault = train(Algorithm::LogisticRegression, &given, &frame).unwrap_err();
    assert_eq!(
        (fault.status, fault.reason.as_str()),
        (500, "the value isn't String type")
    );
}

#[test]
fn a_target_needs_another_column() {
    let frame = Frame::of_documents(&[json!({"y": 1.5})]).unwrap();
    let fault = train(Algorithm::LinearRegression, &json!({"target": "y"}), &frame).unwrap_err();
    let expected = "Example had duplicate features, invalid features or no features.";
    assert_eq!(fault.reason, expected);
}

#[test]
fn labels_are_learned_with_numbers_that_nothing_uses() {
    let given =
        json!({"target": "l", "momentum_factor": -1, "beta1": 7, "beta2": 0, "decay_rate": -1});
    train(Algorithm::LogisticRegression, &given, &labels()).unwrap();
    let given = json!({"target": "l", "epochs": -1});
    let fault = train(Algorithm::LogisticRegression, &given, &labels()).unwrap_err();
    assert_eq!(fault.cause, Some("Epochs should not be negative."));
}

#[rstest]
#[case::kmeans(Algorithm::Kmeans, None)]
#[case::linear(
    Algorithm::LinearRegression,
    Some("LINEAR_REGRESSION cannot train and predict at once: train a model, then ask it")
)]
#[case::logistic(
    Algorithm::LogisticRegression,
    Some("LOGISTIC_REGRESSION cannot train and predict at once: train a model, then ask it")
)]
fn who_says_something_about_its_own_rows(
    #[case] algorithm: Algorithm,
    #[case] reason: Option<&str>,
) {
    let refused = algorithm.check_both().err().map(|fault| fault.reason);
    assert_eq!(refused.as_deref(), reason);
}
