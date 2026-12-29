use edgewit_learn::algorithm::Algorithm;
use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    ppl::{
        command::{Action, Command, Learn},
        parser::parse,
        syntax,
    },
    sql::SqlError,
};

fn learn(command: &str) -> Result<Learn, SqlError> {
    let query = parse(&format!("source=a | {command}"))?;
    match query.commands.as_slice() {
        [Command::Learn(learn)] => Ok((**learn).clone()),
        other => panic!("{other:?}"),
    }
}

#[rstest]
#[case::nothing("kmeans", Algorithm::Kmeans, json!({}))]
#[case::groups("KMEANS CENTROIDS = 3 iterations=+5", Algorithm::Kmeans, json!({"centroids": 3, "iterations": 5}))]
#[case::distance("kmeans distance_type='l1'", Algorithm::Kmeans, json!({"distance_type": "L1"}))]
#[case::rows("ad sample_size=64 anomaly_score_threshold=1.5", Algorithm::BatchRcf,
    json!({"sample_size": 64, "anomaly_score_threshold": 1.5}))]
#[case::a_whole_threshold("ad anomaly_score_threshold=2", Algorithm::BatchRcf, json!({"anomaly_score_threshold": 2}))]
#[case::times("ad time_field='ts' time_decay=0.001", Algorithm::FitRcf, json!({"time_field": "ts", "time_decay": 0.001}))]
#[case::ml("ml action='trainandpredict' algorithm='KMeans' centroids=3", Algorithm::Kmeans, json!({"centroids": 3}))]
#[case::the_name_that_opensearch_reads("ml action='trainandpredict' algorithm='kmeans' centroid=3 distType='COSINE'",
    Algorithm::Kmeans, json!({"centroids": 3, "distance_type": "COSINE"}))]
#[case::ml_rows("ml action='trainandpredict' algorithm='rcf' numberTrees=20", Algorithm::BatchRcf, json!({"number_of_trees": 20}))]
#[case::ml_times("ml action='trainandpredict' algorithm='rcf' timeField='ts'", Algorithm::FitRcf, json!({"time_field": "ts"}))]
fn it_says_what_is_learned(
    #[case] command: &str,
    #[case] algorithm: Algorithm,
    #[case] given: Value,
) {
    let learn = learn(command).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(learn.action, Action::Both);
    assert_eq!(learn.algorithm, algorithm);
    assert_eq!(Value::Object(learn.given), given);
    assert_eq!(learn.category, None);
}

#[rstest]
#[case::now("train", "", Action::Train { is_later: false })]
#[case::not_later("train", "async=false", Action::Train { is_later: false })]
#[case::later("train", "async=true", Action::Train { is_later: true })]
#[case::predict("predict", "modelid='m'", Action::Predict("m".to_owned()))]
#[case::the_documented_name("predict", "model_id='m'", Action::Predict("m".to_owned()))]
fn a_model_is_made_or_asked(#[case] action: &str, #[case] more: &str, #[case] expected: Action) {
    let learn = learn(&format!("ml action='{action}' algorithm='kmeans' {more}"));

    assert_eq!(learn.map(|learn| learn.action), Ok(expected));
}

#[rstest]
#[case("ad category_field='k'")]
#[case("ml action='trainandpredict' algorithm='rcf' category_field='k'")]
#[case("ml action='trainandpredict' algorithm='kmeans' category_field='k'")]
fn a_category_is_no_parameter(#[case] command: &str) {
    let learn = learn(command).unwrap_or_else(|error| panic!("{error:?}"));

    assert_eq!(learn.category.as_deref(), Some("k"));
    assert!(learn.given.is_empty());
}

#[rstest]
#[case::a_name_for_a_text("kmeans distance_type=l1", "l1", "kmeans distance_type=l1")]
#[case::a_text_for_a_number("kmeans centroids='2'", "'2'", "kmeans centroids='2'")]
#[case::a_fraction("kmeans centroids=2.5", "2.5", "kmeans centroids=2.5")]
#[case::a_fraction_of_a_tree("ad number_of_trees=30.0", "30.0", "ad number_of_trees=30.0")]
#[case::unknown("kmeans foo=2", "foo", "kmeans foo")]
#[case::a_comma("kmeans centroids=2, iterations=5", ",", "kmeans centroids=2,")]
#[case::no_value("kmeans centroids", "<EOF>", "kmeans centroids")]
#[case::a_name_for_an_action("ml action=train", "train", "ml action=train")]
fn it_is_read_whole(#[case] command: &str, #[case] token: &str, #[case] before: &str) {
    let expected = syntax(token, &format!("source=a | {before}"));

    assert_eq!(learn(command), Err(expected));
}

#[rstest]
#[case::twice(
    "kmeans centroids=2 centroids=3",
    "Multiple entries with same key: centroids=3 and centroids=2"
)]
#[case::a_text_twice(
    "ml action='train' action='train' algorithm='kmeans'",
    "Multiple entries with same key: action=train and action=train"
)]
#[case::distance("kmeans distance_type='zz'", "Wrong distance type")]
#[case::no_algorithm("ml action='train'", "The parameter algorithm is required.")]
#[case::another_algorithm(
    "ml action='train' algorithm='linear_regression'",
    "unsupported algorithm: linear_regression."
)]
#[case::no_action(
    "ml algorithm='kmeans'",
    "Action error. Please indicate train, predict or trainandpredict."
)]
#[case::another_action(
    "ml action='TRAIN' algorithm='kmeans'",
    "Action error. Please indicate train, predict or trainandpredict."
)]
#[case::an_action_that_is_a_number(
    "ml action=1 algorithm='kmeans'",
    "The argument [action] is a text, not [1]"
)]
#[case::no_model(
    "ml action='predict' algorithm='kmeans'",
    "The model ID is required for prediction."
)]
#[case::later(
    "ml action='train' algorithm='kmeans' async='true'",
    "The argument [async] is either true or false"
)]
#[case::unknown(
    "ml action='train' algorithm='kmeans' foo=1",
    "The argument [foo] is not one of this ml command, which takes [centroids, iterations, distance_type]"
)]
#[case::of_the_other_algorithm(
    "ml action='train' algorithm='kmeans' sampleSize=1",
    "The argument [sample_size] is not one of this ml command, which takes [centroids, iterations, distance_type]"
)]
#[case::later_without_a_model(
    "ml action='trainandpredict' algorithm='kmeans' async=true",
    "The argument [async] is not one of this ml command, which takes [centroids, iterations, distance_type]"
)]
#[case::a_model_for_each_category(
    "ml action='train' algorithm='kmeans' category_field='k'",
    "The argument [category_field] would need a model for each category: train one after the other"
)]
#[case::a_large_number(
    "kmeans centroids=3000000000",
    "Numeric value (3000000000) out of range of int"
)]
fn it_is_refused(#[case] command: &str, #[case] details: &str) {
    let error = learn(command).err().unwrap_or_else(|| panic!("{command}"));

    assert_eq!(
        (error.status, error.reason.as_str()),
        (400, "Invalid Query")
    );
    assert_eq!(error.details, details);
}
