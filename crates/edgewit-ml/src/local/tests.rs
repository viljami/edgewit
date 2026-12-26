//! What a request to register a model that runs inside Edgewit says.

use rstest::rstest;

use super::*;
use crate::model::{Model, Registration, Source, State};

fn body(changes: &Value) -> Value {
    let mut body = json!({"name": "huggingface/a/b", "version": "1.0", "model_format": "onnx"});
    for (name, value) in changes.as_object().unwrap() {
        body[name] = value.clone();
    }
    body
}

fn vectors() -> Value {
    json!({"model_type": "bert", "embedding_dimension": 3, "framework_type": "sentence_transformers",
        "pooling_mode": "mean", "normalize_result": true})
}

fn read(changes: &Value) -> Registration {
    Registration::read(&body(changes)).unwrap()
}

fn content(wanted: &Registration) -> &Content {
    match &wanted.source {
        Source::Content(content) => content,
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_model_shows_what_it_is_made_of() {
    let hash = "a".repeat(64);
    let mut wanted = read(&json!({"url": "https://x/m.zip", "model_config": vectors(),
        "model_format": "TORCH_SCRIPT", "model_content_hash_value": hash}));
    assert_eq!(content(&wanted).model_format, Format::TorchScript);
    if let Source::Content(content) = &mut wanted.source {
        content.model_content_size_in_bytes = 10_000_001;
    }
    let mut model = Model::new(wanted, "g".to_owned(), 1, 10);
    let expected = json!({"name": "huggingface/a/b", "model_group_id": "g", "algorithm": "TEXT_EMBEDDING",
        "model_version": "1", "model_format": "TORCH_SCRIPT", "model_state": "REGISTERED",
        "model_content_size_in_bytes": 10_000_001, "model_content_hash_value": hash, "total_chunks": 2,
        "model_config": {"model_type": "bert", "embedding_dimension": 3, "framework_type": "SENTENCE_TRANSFORMERS",
            "pooling_mode": "MEAN", "normalize_result": true},
        "created_time": 10, "last_updated_time": 10, "last_registered_time": 10, "is_hidden": false});
    assert_eq!(model.show(), expected);
    model.deploy("n", 20);
    assert_eq!(model.show()["last_registered_time"], 10);
    let written = serde_json::to_string(&model).unwrap();
    assert_eq!(serde_json::from_str::<Model>(&written).unwrap(), model);
}

#[rstest]
#[case::whole(
    "huggingface/sentence-transformers/msmarco", "1.0.3",
    Some(("https://r/huggingface/sentence-transformers/msmarco/1.0.3/onnx", "sentence-transformers_msmarco-1.0.3-onnx.zip"))
)]
#[case::one_word("m", "1", Some(("https://r/m/1/onnx", "m-1-onnx.zip")))]
#[case::upwards("a/../b", "1", None)]
#[case::a_query("a?b", "1", None)]
#[case::upwards_in_the_version("a", "..", None)]
#[case::no_name("", "1", None)]
fn a_pretrained_model_has_its_place(
    #[case] name: &str,
    #[case] version: &str,
    #[case] expected: Option<(&str, &str)>,
) {
    let wanted = read(&json!({"name": name, "version": version}));
    let found = content(&wanted).pretrained("https://r/", name);
    let expected = expected.map(|(dir, file)| (dir.to_owned(), file.to_owned()));
    assert_eq!(found.ok(), expected);
}

#[test]
fn a_repository_says_what_a_pretrained_model_is() {
    let mut wanted = read(&json!({}));
    let mut said = json!({"model_task_type": "TEXT_EMBEDDING", "model_content_hash_value": "h", "model_config": vectors()});
    wanted
        .complete(&said, "https://r/m.zip".to_owned())
        .unwrap();
    assert_eq!(wanted.config.as_ref().unwrap()["pooling_mode"], "MEAN");
    assert_eq!(content(&wanted).url.as_deref(), Some("https://r/m.zip"));
    assert_eq!(
        content(&wanted).model_content_hash_value.as_deref(),
        Some("h")
    );

    let mut refused = |said: &Value| wanted.complete(said, String::new()).unwrap_err().reason;
    said["function_name"] = json!("QUESTION_ANSWERING");
    assert_eq!(
        refused(&said),
        "[function_name] QUESTION_ANSWERING is not supported by Edgewit"
    );
    let empty = json!({"function_name": "text_embedding"});
    assert_eq!(refused(&empty), "model config is null");
}

#[test]
fn a_model_inside_edgewit_changes_but_gets_no_connector() {
    let wanted = read(&json!({"url": "https://x/m.zip", "model_config": vectors()}));
    let mut model = Model::new(wanted, "g".to_owned(), 1, 10);
    let changes = json!({"name": "new", "model_config": {"pooling_mode": "cls"}});
    model.update(&changes, 20).unwrap();
    let config = model.model_config.as_ref().unwrap();
    assert_eq!(
        (
            model.name.as_str(),
            &config["pooling_mode"],
            &config["embedding_dimension"]
        ),
        ("new", &json!("CLS"), &json!(3))
    );
    for connector in [json!({"connector_id": "c"}), json!({"connector": {}})] {
        let refused = model.update(&connector, 30).unwrap_err();
        assert_eq!(
            refused,
            Refusal::status(400, "This model has no connector: it runs inside Edgewit")
        );
    }
}

#[test]
fn a_model_inside_edgewit_is_deployed_before_it_is_called() {
    let wanted = read(&json!({"url": "https://x/m.zip", "model_config": vectors()}));
    let mut model = Model::new(wanted, "g".to_owned(), 1, 10);
    let refused = Refusal::bad("Model not ready yet. Please deploy the model first.");
    assert_eq!(model.check_call("m", true), Err(refused.clone()));
    model.deploy("n", 20);
    assert_eq!(model.check_call("m", false), Ok(()));
    model.model_state = State::DeployFailed;
    assert_eq!(model.check_call("m", true), Err(refused));
    assert_eq!(model.show()["model_state"], "DEPLOY_FAILED");
}

#[rstest]
#[case::vectors(Function::TextEmbedding, "text_embedding", "text_similarity")]
#[case::comparisons(Function::TextSimilarity, "text_similarity", "text_embedding")]
#[case::words(Function::SparseEncoding, "sparse_encoding", "text_embedding")]
#[case::words_of_questions(Function::SparseTokenize, "sparse_tokenize", "zork")]
fn a_model_does_one_thing(#[case] function: Function, #[case] own: &str, #[case] other: &str) {
    assert_eq!(Function::named(function.name()), Some(function));
    assert_eq!(function.name(), own.to_uppercase());
    assert_eq!(function.check(own), Ok(()));
    assert_eq!(function.check("REMOTE"), Ok(()));
    let refused = Refusal::bad(format!("The model runs [{own}], not [{other}]"));
    assert_eq!(function.check(other), Err(refused));
}

#[test]
fn a_model_that_compares_texts_has_no_vectors_to_describe() {
    let wanted = json!({"function_name": "text_similarity", "url": "https://x/m.zip", "model_config": {"model_type": "bert"}});
    let wanted = read(&wanted);
    assert_eq!(content(&wanted).function, Function::TextSimilarity);
    let model = Model::new(wanted, "g".to_owned(), 1, 10);
    assert_eq!(model.show()["algorithm"], "TEXT_SIMILARITY");
    let refused = body(
        &json!({"function_name": "text_similarity", "url": "https://x/m.zip", "model_config": {}}),
    );
    let refused = Registration::read(&refused).unwrap_err();
    assert_eq!(refused.reason, "model type is null");
}

#[test]
fn a_repository_says_that_a_pretrained_model_compares_texts() {
    let mut wanted = read(&json!({}));
    let said =
        json!({"model_task_type": "text_similarity", "model_config": {"model_type": "bert"}});
    wanted.complete(&said, String::new()).unwrap();
    assert_eq!(content(&wanted).function, Function::TextSimilarity);
}

#[rstest]
#[case::encoder("sparse_encoding", "SPARSE_TOKENIZE")]
#[case::tokenizer("sparse_tokenize", "SPARSE_ENCODING")]
fn models_that_find_words_stand_in_for_each_other_and_need_no_config(
    #[case] name: &str,
    #[case] other: &str,
) {
    let wanted = read(&json!({"function_name": name, "url": "https://x/m.zip"}));
    let function = content(&wanted).function;
    assert_eq!(function.name(), name.to_uppercase());
    assert_eq!(function.check(other), Ok(()));
    let mut wanted = read(&json!({}));
    let said = json!({"function_name": name});
    wanted.complete(&said, String::new()).unwrap();
    assert_eq!(
        (content(&wanted).function, &wanted.config),
        (function, &None)
    );
}

#[test]
fn a_model_that_was_kept_before_there_were_functions_makes_vectors() {
    let kept: Content = serde_json::from_value(json!({"model_format": "ONNX"})).unwrap();
    assert_eq!(kept.function, Function::TextEmbedding);
}
