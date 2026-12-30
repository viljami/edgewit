use rstest::rstest;
use serde_json::{Value, json};

use super::*;
use crate::{
    aggs::{
        request::AggKind,
        tests::{cause, kind_of},
    },
    error::ErrorKind,
};

fn heuristic(name: &str, options: &Value) -> Heuristic {
    match kind_of("significant_terms", &json!({"field": "x", name: options})) {
        Ok(AggKind::Significant(asked)) => asked.heuristic,
        other => panic!("{other:?}"),
    }
}

fn counts(with: u64, documents: u64, background_with: u64, background: u64) -> Counts {
    Counts {
        with,
        documents,
        background_with,
        background,
    }
}

fn scored(by: &Heuristic, counts: &Counts) -> Result<f64, IndexError> {
    by.scorer(&Shelf::default())?.score(counts)
}

/// The scores OpenSearch 3.10.1 gives.
#[rstest]
#[case::jlh("jlh", json!({}), (4, 8, 5, 40), 1.5)]
#[case::jlh_of_a_rarer_value("jlh", json!({}), (1, 8, 20, 40), 0.0)]
#[case::jlh_of_a_value_as_usual("jlh", json!({}), (4, 8, 20, 40), 0.0)]
#[case::jlh_of_a_value_the_background_lacks("jlh", json!({}), (4, 8, 0, 40), 9.5)]
#[case::jlh_of_an_empty_bucket("jlh", json!({}), (0, 0, 5, 40), 0.0)]
#[case::jlh_of_an_empty_background("jlh", json!({}), (0, 1, 0, 0), 0.0)]
#[case::percentage("percentage", json!({}), (4, 8, 5, 40), 0.8)]
#[case::percentage_of_nothing("percentage", json!({}), (4, 8, 0, 40), 0.0)]
#[case::script("script_heuristic", json!({"script": "params._subset_freq * 1000 + params._subset_size * 100 + params._superset_freq * 10 + params._superset_size"}), (1, 2, 3, 4), 1234.0)]
#[case::gnd("gnd", json!({}), (5, 5, 5, 40), 1.0)]
#[case::gnd_of_no_document("gnd", json!({}), (0, 8, 5, 40), 0.0)]
#[case::chi_square("chi_square", json!({}), (4, 8, 8, 40), 5.625)]
#[case::chi_square_of_a_rarer_value("chi_square", json!({}), (1, 8, 20, 40), f64::NEG_INFINITY)]
#[case::chi_square_of_all_values("chi_square", json!({"include_negatives": true}), (1, 8, 20, 40), 5.625)]
#[case::information_of_a_rarer_value("mutual_information", json!({}), (1, 8, 20, 40), f64::NEG_INFINITY)]
fn a_heuristic_scores_a_value(
    #[case] name: &str,
    #[case] options: Value,
    #[case] (with, documents, background_with, background): (u64, u64, u64, u64),
    #[case] expected: f64,
) {
    let counts = counts(with, documents, background_with, background);
    let score = scored(&heuristic(name, &options), &counts).unwrap();
    assert!(
        score.total_cmp(&expected).is_eq() || (score - expected).abs() < 1e-12,
        "{score}"
    );
}

/// The information two halves share is one bit when each has a value of its own, and none when both have it as often.
#[rstest]
#[case::one_bit((20, 20, 20, 40), 1.0)]
#[case::none((10, 20, 20, 40), 0.0)]
fn mutual_information_is_in_bits(
    #[case] (with, documents, background_with, background): (u64, u64, u64, u64),
    #[case] expected: f64,
) {
    let counts = counts(with, documents, background_with, background);
    let score = scored(&heuristic("mutual_information", &json!({})), &counts).unwrap();
    assert!((score - expected).abs() < 1e-12, "{score}");
}

/// A background that leaves out the documents of the bucket is the rest itself.
#[test]
fn a_background_apart_from_the_bucket() {
    let apart = heuristic("chi_square", &json!({"background_is_superset": false}));
    let within = heuristic("chi_square", &json!({}));
    let score = |by: &Heuristic, counts: Counts| scored(by, &counts).unwrap();
    assert!(
        (score(&apart, counts(4, 8, 4, 32)) - score(&within, counts(4, 8, 8, 40))).abs() < 1e-12
    );
}

#[rstest]
#[case::more_with_it_than_in_the_bucket("jlh", (9, 8, 9, 40), "subsetFreq > subsetSize, in JLHScore")]
#[case::more_with_it_than_in_the_background("percentage", (4, 8, 41, 40), "supersetFreq > supersetSize, in PercentageScore")]
#[case::fewer_with_it("chi_square", (4, 8, 3, 40), "subsetFreq > supersetFreq, does your background filter")]
#[case::a_smaller_background("gnd", (4, 8, 5, 7), "subsetSize > supersetSize, does your background filter")]
#[case::fewer_without_it("mutual_information", (1, 8, 9, 10), "supersetFreq - subsetFreq > supersetSize - subsetSize, does your background filter")]
fn counts_that_cannot_be_are_refused(
    #[case] name: &str,
    #[case] (with, documents, background_with, background): (u64, u64, u64, u64),
    #[case] why: &str,
) {
    let counts = counts(with, documents, background_with, background);
    let refused = scored(&heuristic(name, &json!({})), &counts).unwrap_err();
    assert_eq!(refused.kind, ErrorKind::IllegalArgumentException);
    assert!(refused.reason.starts_with(why), "{}", refused.reason);
}

#[rstest]
#[case::no_object("jlh", json!(1), "[1:54] [jlh] Expected START_OBJECT but was: VALUE_NUMBER")]
#[case::an_option_it_lacks("jlh", json!({"include_negatives": true}), "[1:55] [jlh] unknown field [include_negatives]")]
#[case::negatives_of_a_distance("gnd", json!({"include_negatives": true}), "[1:55] [gnd] unknown field [include_negatives]")]
#[case::no_script("script_heuristic", json!({}), "Required [script]")]
#[case::another_name("x", json!({}), "[1:52] unknown field [x]")]
fn a_heuristic_it_does_not_know_is_refused(
    #[case] name: &str,
    #[case] options: Value,
    #[case] why: &str,
) {
    let refused = kind_of("significant_terms", &json!({"field": "x", name: options}));
    assert_eq!(cause(refused), why);
}
