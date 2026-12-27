//! What is asked of models, and what documents then get.

use rstest::rstest;
use serde_json::json;

use super::*;

fn request(model: &str, texts: &[&str]) -> Request {
    Request {
        model: model.to_owned(),
        wish: Wish::Vector,
        texts: texts.iter().map(|text| (*text).to_owned()).collect(),
    }
}

#[test]
fn a_document_waits_until_the_model_answered() {
    let mut models = Models::default();
    assert_eq!(
        models.answers("m", Wish::Vector, &["a", "b"], 1).unwrap(),
        None
    );
    assert_eq!(models.pending(), 2);
    assert!(models.take_wait());
    assert!(!models.take_wait(), "only once");
    let asked = models.requests();
    assert_eq!(asked, [request("m", &["a", "b"])]);
    assert_eq!(models.pending(), 0);
    let vectors = vec![json!([1]), json!([2])];
    models.answer(request("m", &["a", "b"]), Ok(vectors));
    let known = models
        .answers("m", Wish::Vector, &["b", "a", "b"], 1)
        .unwrap();
    assert_eq!(known, Some(vec![json!([2]), json!([1]), json!([2])]));
    assert!(!models.take_wait());
}

#[test]
fn only_what_is_missing_is_asked_and_each_model_apart() {
    let mut models = Models::default();
    models.answer(request("m", &["a"]), Ok(vec![json!([1])]));
    models.answers("m", Wish::Vector, &["a", "b"], 1).unwrap();
    models.answers("other", Wish::Vector, &["a"], 1).unwrap();
    let asked = models.requests();
    assert_eq!(asked, [request("m", &["b"]), request("other", &["a"])]);
}

#[test]
fn the_scores_for_a_question_are_neither_those_for_another_nor_vectors() {
    let mut models = Models::default();
    let asked = |question: &str| Request {
        wish: Wish::Score(question.to_owned()),
        ..request("m", &["a"])
    };
    assert_eq!(
        models
            .answers("m", Wish::Score("q".to_owned()), &["a"], 1)
            .unwrap(),
        None
    );
    assert_eq!(
        models
            .answers("m", Wish::Score("r".to_owned()), &["a"], 1)
            .unwrap(),
        None
    );
    assert_eq!(models.answers("m", Wish::Vector, &["a"], 1).unwrap(), None);
    let requests = models.requests();
    assert_eq!(requests, [asked("q"), asked("r"), request("m", &["a"])]);
    models.answer(asked("q"), Ok(vec![json!(0.5)]));
    assert_eq!(
        models
            .answers("m", Wish::Score("q".to_owned()), &["a"], 1)
            .unwrap(),
        Some(vec![json!(0.5)])
    );
    assert_eq!(
        models
            .answers("m", Wish::Score("r".to_owned()), &["a"], 1)
            .unwrap(),
        None
    );
    assert_eq!(models.answers("m", Wish::Vector, &["a"], 1).unwrap(), None);
}

#[rstest]
#[case::one_by_one(1, json!([["a", "b"], ["c"], ["d"]]))]
#[case::two_together(2, json!([["a", "b", "c"], ["d"]]))]
#[case::all_together(9, json!([["a", "b", "c", "d"]]))]
fn a_request_has_the_texts_of_a_batch_of_documents_and_none_twice(
    #[case] batch: usize,
    #[case] expected: Value,
) {
    let mut models = Models::default();
    for texts in [&["a", "b", "a"][..], &["b"], &["c"], &["d", "a"]] {
        models.answers("m", Wish::Vector, texts, batch).unwrap();
    }
    let asked: Vec<_> = models
        .requests()
        .into_iter()
        .map(|request| request.texts)
        .collect();
    assert_eq!(json!(asked), expected);
}

#[test]
fn an_error_is_the_answer_of_its_texts_only() {
    let mut models = Models::default();
    let error = IndexError::illegal_argument("no");
    models.answer(request("m", &["a"]), Err(error.clone()));
    models.answer(request("m", &["b"]), Ok(vec![json!([1])]));
    assert_eq!(
        models
            .answers("m", Wish::Vector, &["b", "a"], 1)
            .unwrap_err(),
        error
    );
    assert!(
        models
            .answers("m", Wish::Vector, &["b"], 1)
            .unwrap()
            .is_some()
    );
}

#[test]
fn there_is_an_answer_for_each_text() {
    let mut models = Models::default();
    models.answer(request("m", &["a", "b"]), Ok(vec![json!([1])]));
    let refused = models.answers("m", Wish::Vector, &["a"], 1).unwrap_err();
    assert_eq!(refused.reason, "the model [m] gave 1 answers for 2 texts");
}

#[test]
fn the_answers_fit_in_memory() {
    let mut models = Models::default();
    let vector = json!(vec![0; MAX_NUMBERS / 2]);
    let answer = |models: &mut Models, text: &str, vector: Value| {
        models.answer(request("m", &[text]), Ok(vec![vector]));
        models.answers("m", Wish::Vector, &[text], 1)
    };
    assert!(answer(&mut models, "a", vector.clone()).is_ok());
    assert!(
        answer(&mut models, "b", vector).is_ok(),
        "as many as may be"
    );
    let refused = answer(&mut models, "c", json!({"w": 1}))
        .unwrap_err()
        .reason;
    assert!(
        refused.starts_with("a model gave more than 4000000 numbers"),
        "{refused}"
    );
}
