use rstest::rstest;

use super::*;

fn made(name: &str, input: &Input) -> Result<Value, String> {
    let made = run(&format!("connector.pre_process.{name}"), input);
    made.map(|texts| json!(texts))
        .map_err(|refusal| refusal.reason)
}

fn docs(docs: &Value) -> Input {
    Input::Docs(docs.as_array().cloned().unwrap_or_default())
}

#[rstest]
#[case::openai("openai.embedding", json!(["a", "b"]), json!({"input": r#"["a","b"]"#}))]
#[case::default("default.embedding", json!(["a"]), json!({"input": r#"["a"]"#}))]
#[case::cohere("cohere.embedding", json!(["a"]), json!({"texts": r#"["a"]"#}))]
#[case::cohere_images("cohere.multimodal_embedding", json!(["a"]), json!({"images": r#"["a"]"#}))]
#[case::bedrock("bedrock.embedding", json!(["a"]), json!({"inputText": "a"}))]
#[case::nova_text("bedrock.nova.text_embedding", json!(["a"]), json!({"inputText": "a"}))]
#[case::nova_image("bedrock.nova.image_embedding", json!(["a"]), json!({"inputImage": "a"}))]
#[case::nova_video("bedrock.nova.video_embedding", json!(["a"]), json!({"inputVideo": "a"}))]
#[case::nova_audio("bedrock.nova.audio_embedding", json!(["a"]), json!({"inputAudio": "a"}))]
#[case::text_alone("bedrock.multimodal_embedding", json!(["a"]), json!({"inputText": "a"}))]
#[case::text_and_image(
    "bedrock.multimodal_embedding", json!(["a", "b"]), json!({"inputText": "a", "inputImage": "b"})
)]
#[case::nova("bedrock.nova.embedding", json!(["a"]), json!({"text": "a"}))]
#[case::nova_part("bedrock.nova.embedding", json!([r#"{"image": "i"}"#]), json!({"image": "i"}))]
fn texts_become_parameters(#[case] name: &str, #[case] texts: Value, #[case] expected: Value) {
    assert_eq!(made(name, &docs(&texts)), Ok(expected));
}

#[rstest]
#[case::bedrock("bedrock.embedding", json!([null]), "No input text provided")]
#[case::image("bedrock.nova.image_embedding", json!([]), "No input image provided")]
#[case::text_and_image("bedrock.multimodal_embedding", json!([null]), "No input text or image provided")]
#[case::rerank(
    "cohere.rerank", json!(["a"]), "This pre_process_function can only support TextSimilarityInputDataSet"
)]
fn texts_that_a_function_cannot_use_are_refused(
    #[case] name: &str,
    #[case] texts: Value,
    #[case] reason: &str,
) {
    assert_eq!(made(name, &docs(&texts)), Err(reason.to_owned()));
}

#[test]
fn a_query_and_its_texts_become_parameters() {
    let input = Input::Similarity {
        query: "q".to_owned(),
        docs: vec![json!("a"), json!("b")],
    };
    let expected = json!({"query": "q", "documents": r#"["a","b"]"#, "top_n": "2"});
    assert_eq!(made("cohere.rerank", &input), Ok(expected.clone()));
    assert_eq!(made("default.rerank", &input), Ok(expected));

    let made = made("bedrock.rerank", &input).unwrap();
    assert_eq!(made["numberOfResults"], "2");
    let list = |name: &str| serde_json::from_str::<Value>(made[name].as_str().unwrap()).unwrap();
    let query = json!([{"type": "TEXT", "textQuery": {"text": "q"}}]);
    assert_eq!(list("queries"), query);
    let source = json!({"type": "INLINE", "inlineDocumentSource": {"type": "TEXT", "textDocument": {"text": "b"}}});
    assert_eq!(list("sources")[1], source);
}

#[test]
fn an_embedding_takes_no_query() {
    let input = Input::Similarity {
        query: "q".to_owned(),
        docs: Vec::new(),
    };
    let reason = "This pre_process_function can only support TextDocsInputDataSet which including a list of string \
                  with key 'text_docs'";
    assert_eq!(made("openai.embedding", &input), Err(reason.to_owned()));
}

#[test]
fn parameters_stay_as_they_are() {
    let parameters = Texts::from([("a".to_owned(), "b".to_owned())]);
    let input = Input::Parameters(parameters);
    assert_eq!(made("cohere.rerank", &input), Ok(json!({"a": "b"})));
}
