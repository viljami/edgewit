use num_traits::AsPrimitive;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Batch, BatchGiven, keep};
use crate::{
    algorithm::{Algorithm, Parameters},
    frame::{Cell, Frame},
    testing::{asked, column, frame, learned, rows},
};

/// What the library for Java 3.0-rc3 says of the same rows with the same seed.
#[test]
fn scores_are_those_of_the_library() {
    let recorded = include_str!("../recorded/scores.txt");
    for forest in recorded.split("batch ").skip(1) {
        let (head, scores) = forest.split_once('\n').unwrap();
        let set_up: Vec<i32> = head.split(' ').map(|n| n.parse().unwrap()).collect();
        let table = rows(set_up[0].as_(), set_up[1].as_(), set_up[2].as_());
        let given = json!({"number_of_trees": set_up[3], "sample_size": set_up[4], "output_after": set_up[5]});
        let given = BatchGiven::read(Some(&given)).unwrap();
        let (_, said) = Batch::learn(&table, &given, &|| true).unwrap();
        let said = said.show();
        for (at, score) in scores.lines().enumerate() {
            let found = said["rows"][at]["values"][0]["value"].as_f64().unwrap();
            let score: f64 = score.parse().unwrap();
            assert!(
                (found - score).abs() < 1e-6 * score.max(1.0),
                "{head}, row {at}: {found} is not {score}"
            );
        }
    }
}

/// 120 rows around (10, 5), one far away, and one more of the first.
fn usual() -> Frame {
    let mut table = vec![rows(36, 2, 1).rows; 4].concat();
    table.push(vec![90.0, 1.0]);
    table.push(table[0].clone());
    let rows: Vec<&[f64]> = table.iter().map(Vec::as_slice).collect();
    frame(&["a", "b"], &rows)
}

fn scores(said: &Frame) -> Vec<f64> {
    let scores = column(said, "score");
    scores.iter().map(|score| score.as_f64().unwrap()).collect()
}

#[test]
fn a_row_far_away_is_an_anomaly() {
    let (said, model) = learned(Algorithm::BatchRcf, &json!({}), &usual()).unwrap();
    let anomalous = column(&said, "anomalous");
    assert_eq!(anomalous[143..], [json!(false), json!(true), json!(false)]);
    let scores = scores(&said);
    assert!(scores[..32].iter().all(|score| *score == 0.0) && scores[32] > 0.0);
    assert!(scores[144] > 5.0, "{}", scores[144]);

    let rows = frame(&["a", "b"], &[&[3.0, 3.0], &[60.0, 5.0]]);
    let said = asked(&model, &json!({}), &rows).unwrap();
    assert_eq!(column(&said, "anomalous"), [json!(false), json!(true)]);
    let strict = asked(&model, &json!({"anomaly_score_threshold": 0.01}), &rows).unwrap();
    assert_eq!(column(&strict, "anomalous"), [json!(true), json!(true)]);
}

#[rstest]
#[case::none(0, false)]
#[case::less_than_none(-1, false)]
#[case::some(40, true)]
fn a_part_of_the_rows_is_learned(#[case] size: i32, #[case] speaks: bool) {
    let given = json!({"training_data_size": size});
    let (said, model) = learned(Algorithm::BatchRcf, &given, &usual()).unwrap();
    assert_eq!(scores(&said)[145] > 0.0, speaks);
    let said = asked(&model, &json!({}), &usual()).unwrap();
    assert_eq!(scores(&said)[0] > 0.0, speaks);
}

#[test]
fn rows_after_the_learned_ones_are_not_learned() {
    let given = json!({"training_data_size": 40});
    let (_, model) = learned(Algorithm::BatchRcf, &given, &usual()).unwrap();
    let mut first = usual();
    first.rows.truncate(40);
    let (_, other) = learned(Algorithm::BatchRcf, &json!({}), &first).unwrap();
    let said = |model| asked(model, &json!({}), &usual()).unwrap();
    assert_eq!(said(&model), said(&other));
}

/// The columns are those with the same names, or with other names those at the same place.
#[test]
fn columns_have_their_places() {
    let (_, model) = learned(Algorithm::BatchRcf, &json!({}), &usual()).unwrap();
    let said = |names: &[&str], row: &[f64]| {
        let said = asked(&model, &json!({}), &frame(names, &[row]));
        said.map(|said| scores(&said)[0])
    };
    let expected = said(&["a", "b"], &[90.0, 1.0]);
    assert_eq!(said(&["b", "a"], &[1.0, 90.0]), expected);
    assert_eq!(said(&["b", "c", "a"], &[1.0, 7.0, 90.0]), expected);
    assert_eq!(said(&["x", "y"], &[90.0, 1.0]), expected);
    let fault = said(&["a"], &[90.0]).unwrap_err();
    assert_eq!(
        fault.reason,
        "The model knows [a, b], and the rows have [a]"
    );
}

/// 200 rows of a wave with a peak at the end, one every minute.
fn wave(field: &str) -> Frame {
    let value = |at: i32| {
        if at == 199 {
            60.0
        } else {
            10.0 + (f64::from(at) / 3.0).sin()
        }
    };
    let row = |at: i32| {
        vec![
            Cell::Whole("LONG", 1_700_000_000_000 + 60_000 * i64::from(at)),
            Cell::Number("DOUBLE", value(at)),
        ]
    };
    Frame {
        columns: vec![(field.to_owned(), "LONG"), ("v".to_owned(), "DOUBLE")],
        rows: (0..200).map(row).collect(),
    }
}

fn grades(said: &Frame) -> Vec<f64> {
    let grades = column(said, "anomaly_grade");
    grades.iter().map(|grade| grade.as_f64().unwrap()).collect()
}

#[test]
fn a_peak_in_a_wave_is_an_anomaly() {
    let (said, model) = learned(Algorithm::FitRcf, &json!({}), &wave("timestamp")).unwrap();
    let grades_there = grades(&said);
    assert_eq!(column(&said, "anomaly_grade")[199], json!(1.0));
    assert!(
        grades_there[100..199].iter().all(|grade| *grade == 0.0),
        "{grades_there:?}"
    );
    let first = scores(&said).iter().position(|score| *score > 0.0);
    assert_eq!(first, Some(39));
    assert_eq!(column(&said, "timestamp")[1], json!(1_700_000_060_000_i64));

    let mut next = wave("timestamp");
    next.rows.truncate(1);
    let said = asked(&model, &json!({}), &next).unwrap();
    assert!(
        scores(&said)[0] > 1.0,
        "the peak is still among the last rows"
    );
}

/// The time field can have any name, which each request has to say.
#[test]
fn the_time_field_has_a_name() {
    let given = json!({"time_field": "t"});
    let (said, model) = learned(Algorithm::FitRcf, &given, &wave("t")).unwrap();
    assert_eq!(column(&said, "t").len(), 200);
    assert_eq!(
        scores(&asked(&model, &given, &wave("t")).unwrap()).len(),
        200
    );
    let fault = asked(&model, &json!({}), &wave("t")).unwrap_err();
    assert_eq!(fault.reason, "The rows have no time field [timestamp]");
}

const DIMENSIONS: &str = "dimensions must be greater than 0";
const AFTER: &str = "outputAfter must be smaller or equal to sampleSize";
const RATE: &str = "incorrect discount parameter";

#[rstest]
#[case::trees(json!({"number_of_trees": 0}), "numberOfTrees must be greater than 0")]
#[case::sample(json!({"sample_size": 0}), "sampleSize must be greater than 0")]
#[case::small_sample(json!({"sample_size": 31}), AFTER)]
#[case::after(json!({"output_after": 0}), "outputAfter must be greater than 0")]
#[case::long_after(json!({"output_after": 257}), AFTER)]
#[case::large(json!({"number_of_trees": 256}), "[number_of_trees] times [sample_size] can be at most 65535")]
#[case::together(json!({"shingle_size": 0}), DIMENSIONS)]
#[case::decay(json!({"time_decay": -0.1}), "timeDecay must be greater than or equal to 0")]
#[case::all_decay(json!({"time_decay": 1}), RATE)]
#[case::rate(json!({"anomaly_rate": -0.1}), RATE)]
#[case::always(json!({"anomaly_rate": 1}), RATE)]
fn a_forest_that_cannot_grow_is_refused(#[case] given: Value, #[case] reason: &str) {
    let fault = learned(Algorithm::FitRcf, &given, &wave("timestamp")).unwrap_err();
    assert_eq!(fault.reason, reason);
    if given
        .get("number_of_trees")
        .or(given.get("sample_size"))
        .or(given.get("output_after"))
        .is_some()
    {
        let fault = learned(Algorithm::BatchRcf, &given, &usual()).unwrap_err();
        assert_eq!(fault.reason, reason);
    }
}

#[rstest]
#[case::small(json!({"number_of_trees": 1, "sample_size": 32, "output_after": 32}))]
#[case::large(json!({"number_of_trees": 255, "sample_size": 257}))]
#[case::no_decay(json!({"time_decay": 0, "anomaly_rate": 0}))]
#[case::one_at_a_time(json!({"shingle_size": 1, "output_after": 1}))]
fn a_forest_grows(#[case] given: Value) {
    let (said, _) = learned(Algorithm::FitRcf, &given, &wave("timestamp")).unwrap();
    assert!(scores(&said)[199] > 1.0);
}

#[test]
fn a_tree_of_one_row_grows() {
    let given = json!({"number_of_trees": 1, "sample_size": 1, "output_after": 1});
    let (said, _) = learned(Algorithm::BatchRcf, &given, &usual()).unwrap();
    assert_eq!(said.rows.len(), 146);
}

#[rstest]
#[case::trees(json!({"number_of_trees": 20}))]
#[case::sample(json!({"sample_size": 40}))]
#[case::after(json!({"output_after": 50}))]
#[case::together(json!({"shingle_size": 7}))]
#[case::decay(json!({"time_decay": 0.01}))]
fn a_parameter_changes_the_scores(#[case] given: Value) {
    let of = |given: &Value| {
        scores(
            &learned(Algorithm::FitRcf, given, &wave("timestamp"))
                .unwrap()
                .0,
        )
    };
    assert_ne!(of(&given), of(&json!({})));
}

#[test]
fn a_time_alone_is_nothing_to_learn() {
    let mut alone = wave("timestamp");
    alone.columns.pop();
    for row in &mut alone.rows {
        row.pop();
    }
    let fault = learned(Algorithm::FitRcf, &json!({}), &alone).unwrap_err();
    assert_eq!(fault.reason, DIMENSIONS);
}

#[test]
fn a_number_too_large_is_refused() {
    let rows = frame(&["a"], &[&[1.0], &[-1e39]]);
    let fault = learned(Algorithm::BatchRcf, &json!({}), &rows).unwrap_err();
    assert_eq!(
        fault.reason,
        "The number [-1000000000000000000000000000000000000000] is too large"
    );
    let (_, model) = learned(Algorithm::BatchRcf, &json!({}), &frame(&["a"], &[&[1.0]])).unwrap();
    assert!(asked(&model, &json!({}), &rows).is_err());
}

#[test]
fn a_model_too_large_is_refused() {
    let most = 2 * 1024 * 1024 / 4 * 3;
    // Three bytes say how long the list is.
    assert!(keep(&vec![7_u8; most - 3]).is_ok());
    let fault = keep(&vec![7_u8; most]).unwrap_err();
    let expected = "The model would take more than 2mb: choose a lower [number_of_trees] or [sample_size], or fewer columns";
    assert_eq!(fault.reason, expected);
}

#[test]
fn work_that_is_not_wanted_ends() {
    for (algorithm, rows) in [
        (Algorithm::BatchRcf, usual()),
        (Algorithm::FitRcf, wave("timestamp")),
    ] {
        let given = Parameters::read(algorithm, None).unwrap();
        let said = given.train_and_predict(&rows, &|| false).unwrap();
        assert_eq!(said.rows.len(), 0);
    }
}

#[test]
fn a_model_is_kept_as_text() {
    for (algorithm, rows) in [
        (Algorithm::BatchRcf, usual()),
        (Algorithm::FitRcf, wave("timestamp")),
    ] {
        let (_, model) = learned(algorithm, &json!({}), &rows).unwrap();
        let text = serde_json::to_string(&model).unwrap();
        let again: crate::algorithm::Trained = serde_json::from_str(&text).unwrap();
        assert_eq!(
            asked(&again, &json!({}), &rows),
            asked(&model, &json!({}), &rows)
        );
    }
}
