use rstest::rstest;
use serde_json::{Value, json};

use super::{Distance, Model, Parameters, move_to_the_middle};
use crate::frame::{Frame, Table};

fn table(names: &[&str], rows: &[&[f64]]) -> Table {
    Table {
        names: names.iter().map(|name| (*name).to_owned()).collect(),
        rows: rows.iter().map(|row| row.to_vec()).collect(),
    }
}

fn parameters(given: &Value) -> Parameters {
    Parameters::read(Some(given)).unwrap()
}

fn groups(answer: &Frame) -> Vec<Value> {
    let shown = answer.show();
    let rows = shown["rows"].as_array().unwrap().iter();
    rows.map(|row| row["values"][0]["value"].clone()).collect()
}

fn grouped(rows: &[&[f64]], given: &Value) -> Vec<Value> {
    let rows = table(&["a", "b"], rows);
    let model = Model::train(&rows, &parameters(given), &|| true);
    groups(&model.predict(&rows).unwrap())
}

const APART: [&[f64]; 6] = [
    &[90.0, 90.0],
    &[1.0, 1.0],
    &[91.0, 90.0],
    &[1.0, 2.0],
    &[-80.0, 0.0],
    &[92.0, 91.0],
];

#[rstest]
#[case::two_by_default(json!({}), json!([0, 1, 0, 1, 1, 0]))]
#[case::one(json!({"centroids": 1}), json!([0, 0, 0, 0, 0, 0]))]
#[case::three(json!({"centroids": 3}), json!([0, 1, 0, 1, 2, 0]))]
#[case::straight(json!({"distance_type": "EUCLIDEAN"}), json!([0, 1, 0, 1, 1, 0]))]
#[case::three_by_blocks(json!({"centroids": 3, "distance_type": "L1"}), json!([0, 1, 0, 1, 2, 0]))]
#[case::by_angle(json!({"centroids": 2, "distance_type": "COSINE"}), json!([0, 0, 0, 0, 1, 0]))]
#[case::a_group_a_row(json!({"centroids": 50}), json!([0, 1, 2, 3, 4, 5]))]
fn rows_that_lie_together_are_a_group(#[case] given: Value, #[case] expected: Value) {
    assert_eq!(json!(grouped(&APART, &given)), expected);
}

#[test]
fn equal_rows_are_one_group() {
    let rows: [&[f64]; 3] = [&[1.0, 1.0], &[1.0, 1.0], &[1.0, 1.0]];
    assert_eq!(
        json!(grouped(&rows, &json!({"centroids": 3}))),
        json!([0, 0, 0])
    );
}

#[test]
fn a_centre_moves_to_the_middle_of_its_rows() {
    let rows = table(&["a"], &[&[0.0], &[2.0], &[100.0], &[104.0]]);
    let model = Model::train(&rows, &Parameters::default(), &|| true);
    assert_eq!(model.centres, [[1.0], [102.0]]);
}

#[test]
fn a_group_without_rows_keeps_its_centre() {
    let mut centres = [vec![1.0], vec![9.0]];
    move_to_the_middle(&mut centres, &[vec![2.0], vec![4.0]], &[0, 0]);
    assert_eq!(centres, [vec![3.0], vec![9.0]]);
}

#[rstest]
#[case::same_way(&[1.0, 2.0], &[2.0, 4.0], 0.0)]
#[case::other_way(&[3.0, 4.0], &[-3.0, -4.0], 2.0)]
#[case::between(&[3.0, 4.0], &[4.0, 3.0], 0.04)]
#[case::no_way(&[3.0, 4.0], &[0.0, 0.0], 1.0)]
fn an_angle_is_a_distance(#[case] one: &[f64], #[case] other: &[f64], #[case] expected: f64) {
    let distance = Distance::Cosine.between(one, other);
    assert!((distance - expected).abs() < 1e-9, "{distance}");
}

#[test]
fn more_rounds_move_the_centres_further() {
    let rows: Vec<Vec<f64>> = (0..200_u32)
        .map(|n| vec![f64::from(n * n % 199), f64::from(n)])
        .collect();
    let rows = Table {
        names: vec!["a".to_owned(), "b".to_owned()],
        rows,
    };
    let after = |rounds: i32| {
        let given = parameters(&json!({"centroids": 5, "iterations": rounds}));
        Model::train(&rows, &given, &|| true).centres
    };
    assert_ne!(after(1), after(3));
    assert_eq!(after(500), after(900), "it stops when nothing moves");
}

#[test]
fn columns_are_found_by_name() {
    let rows = table(&["a", "b"], &[&[0.0, 0.0], &[0.0, 9.0]]);
    let model = Model::train(&rows, &Parameters::default(), &|| true);
    let turned = table(&["b", "x", "a"], &[&[9.0, 5.0, 0.0], &[0.0, 5.0, 0.0]]);
    assert_eq!(
        groups(&model.predict(&turned).unwrap()),
        [json!(1), json!(0)]
    );
    let part = table(&["b"], &[&[8.0]]);
    assert_eq!(groups(&model.predict(&part).unwrap()), [json!(1)]);
    let other = model.predict(&table(&["c"], &[&[8.0]])).unwrap_err();
    assert_eq!(
        other.reason,
        "No features found: the model knows [a, b], and the rows have [c]"
    );
}

#[test]
fn work_that_is_not_wanted_ends() {
    let rows = table(&["a"], &[&[0.0], &[2.0], &[100.0]]);
    let given = parameters(&json!({"iterations": i32::MAX, "centroids": i32::MAX}));
    let model = Model::train(&rows, &given, &|| false);
    assert_eq!(model.centres, [[0.0]]);
}

#[test]
fn rows_too_large_to_be_added_up_are_refused() {
    let one = parameters(&json!({"centroids": 1}));
    let learned = |value: f64| {
        let rows = table(&["a"], &[&[value], &[value]]);
        Model::train(&rows, &one, &|| true).checked().map(|_| ())
    };
    assert_eq!(learned(1.0), Ok(()));
    let fault = learned(f64::MAX).unwrap_err();
    assert_eq!(fault.reason, "The numbers are too large to be added up");
}

#[rstest]
#[case::no_group(json!({"centroids": 0}), "K should be positive.")]
#[case::fewer(json!({"centroids": -1}), "K should be positive.")]
#[case::no_round(json!({"iterations": 0}), "Iterations should be positive.")]
fn numbers_are_positive(#[case] given: Value, #[case] reason: &str) {
    let fault = parameters(&given).check().unwrap_err();
    assert_eq!(fault.reason, "Unsupported algorithm: KMEANS");
    assert_eq!(fault.cause, Some(reason));
}

#[rstest]
#[case::text(json!({"centroids": "3"}), "illegal_argument_exception", "Integer value passed as String")]
#[case::part(json!({"centroids": 1.5}), "illegal_argument_exception",
    "1.5 cannot be converted to Integer without data loss")]
#[case::large(json!({"iterations": 3_000_000_000_i64}), "illegal_argument_exception",
    "Numeric value (3000000000) out of range of int")]
#[case::null(json!({"centroids": null}), "input_coercion_exception",
    "Current token (VALUE_NULL) not numeric, cannot use numeric value accessors")]
#[case::distance(json!({"distance_type": "l1"}), "illegal_argument_exception", "Wrong distance type")]
#[case::list(json!([]), "parsing_exception",
    "Failed to parse object: expecting token of type [START_OBJECT] but found [START_ARRAY]")]
fn a_wrong_parameter_is_refused(#[case] given: Value, #[case] kind: &str, #[case] reason: &str) {
    let fault = Parameters::read(Some(&given)).unwrap_err();
    assert_eq!((fault.kind, fault.reason.as_str()), (kind, reason));
}
