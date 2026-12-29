use num_traits::AsPrimitive;
use rstest::rstest;
use serde_json::{Value, json};

use super::{Given, Summary};
use crate::{
    algorithm::Algorithm,
    testing::{asked, column, frame, learned, rows},
};

/// What the library for Java 3.0-rc3 finds in the same rows with the same seed.
#[test]
fn groups_are_those_of_the_library() {
    let recorded = include_str!("../recorded/summaries.txt");
    let mut wrong = Vec::new();
    for summary in recorded.split("summary ").skip(1) {
        let (head, middles) = summary.split_once('\n').unwrap();
        let head: Vec<&str> = head.split(' ').collect();
        let number = |at: usize| head[at].parse::<i32>().unwrap();
        let given = json!({
            "max_k": number(3), "initial_k": number(4), "phase1_reassign": head[5], "distance_type": head[6],
        });
        let table = rows(number(0).as_(), number(1).as_(), number(2).as_());
        let given = Given::read(Some(&given)).unwrap();
        let found = Summary::train(&table, &given, &|| true).unwrap().middles;
        let expected: Vec<Vec<f32>> = middles
            .lines()
            .map(|line| {
                line.split(',')
                    .map(|value| value.parse().unwrap())
                    .collect()
            })
            .collect();
        if found != expected {
            wrong.push(format!("{head:?}: {found:?} is not {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
fn the_largest_group_is_the_first() {
    let rows = frame(
        &["a", "b"],
        &[
            &[0.0, 0.0],
            &[50.0, 9.0],
            &[0.0, 1.0],
            &[50.0, 8.0],
            &[51.0, 9.0],
        ],
    );
    let (said, model) = learned(Algorithm::RcfSummarize, &json!({"max_k": 2}), &rows).unwrap();
    let group = |said| column(said, "ClusterID");
    assert_eq!(group(&said), [1, 0, 1, 0, 0].map(Value::from));
    let turned = frame(&["b", "a"], &[&[0.0, 3.0], &[9.0, 40.0]]);
    let said = asked(&model, &json!({}), &turned).unwrap();
    assert_eq!(group(&said), [json!(1), json!(0)]);
    assert_eq!(said.columns, [("ClusterID".to_owned(), "INTEGER")]);
}

/// Without any parameters, the rows look for their group again each time.
#[test]
fn rows_look_again() {
    let again = |given: Value| {
        Given::read(given.as_object().map(|_| &given))
            .unwrap()
            .again
    };
    assert!(again(json!(null)));
    assert!(!again(json!({})));
    assert!(again(json!({"phase1_reassign": true})));
}

const PARAMETER: &str = "Unsupported algorithm: RCF_SUMMARIZE";
const FLAG: &str = "Failed to parse value [x] as only [true] or [false] are allowed.";

#[rstest]
#[case::none(json!({"max_k": 0}), PARAMETER, Some("max K should be positive"))]
#[case::no_start(json!({"initial_k": 0}), PARAMETER, Some("initial K should be positive"))]
#[case::many(json!({"max_k": 100}), "are you sure you want more elements in the summary?", None)]
#[case::start(json!({"initial_k": 9}), "initial parameter should be at least maximum allowed in final result", None)]
#[case::distance(json!({"distance_type": "LInfinity"}), "Wrong distance type", None)]
#[case::again(json!({"phase1_reassign": "x"}), FLAG, None)]
#[case::parallel(json!({"parallel": "x"}), FLAG, None)]
#[case::number(json!({"parallel": 1}), "Current token (VALUE_NUMBER) not of boolean type", None)]
fn a_wrong_parameter_is_refused(
    #[case] given: Value,
    #[case] reason: &str,
    #[case] cause: Option<&str>,
) {
    let rows = frame(&["a"], &[&[1.0]]);
    let fault = learned(Algorithm::RcfSummarize, &given, &rows).unwrap_err();
    assert_eq!((fault.reason.as_str(), fault.cause), (reason, cause));
}

#[rstest]
#[case::most(json!({"max_k": 99}))]
#[case::start(json!({"initial_k": 10}))]
#[case::one(json!({"max_k": 1, "initial_k": 1}))]
#[case::small_letters(json!({"distance_type": "l1", "parallel": "true"}))]
fn a_parameter_is_taken(#[case] given: Value) {
    let rows = frame(&["a"], &[&[1.0], &[1.0]]);
    let (said, _) = learned(Algorithm::RcfSummarize, &given, &rows).unwrap();
    assert_eq!(column(&said, "ClusterID"), [json!(0), json!(0)]);
}

#[test]
fn a_number_too_large_is_refused() {
    let rows = frame(&["a"], &[&[1e39]]);
    let fault = learned(Algorithm::RcfSummarize, &json!({}), &rows).unwrap_err();
    assert!(fault.reason.ends_with("is too large"), "{}", fault.reason);
}

#[test]
fn work_that_is_not_wanted_ends() {
    let given = Given::read(Some(&json!({"max_k": 2}))).unwrap();
    let summary = Summary::train(&rows(80, 2, 4), &given, &|| false).unwrap();
    assert!(summary.middles.len() > 2);
}
