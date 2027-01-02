//! The documents and errors are those of OpenSearch 3.10.1, unless a test says something else. The model `dense` makes of a text
//! how long it is, and `sparse` its words, each with a tenth of its length.

use std::collections::BTreeMap;

use rstest::rstest;

use super::*;
use crate::{
    error::ErrorKind,
    ingest::{
        models::Request,
        processor::{Target, tests::document},
    },
    mapping::Mappings,
};

const DENSE: &str = "REMOTE_TEXT_EMBEDDING";
const SPARSE: &str = "REMOTE_SPARSE_ENCODING";

fn meta(properties: &Value) -> IndexMeta {
    let mut meta = IndexMeta::new("logs").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    meta
}

/// An object with the embedding `made` by a model of this `kind`.
fn info(made: &str, value: &Value, kind: &str) -> Value {
    let id = if kind == DENSE { "dense" } else { "sparse" };
    json!({made: value, "model": {"id": id, "name": format!("the {id} one"), "type": kind}})
}

fn answers(request: &Request) -> Result<Vec<Value>, IndexError> {
    let answers = request.texts.iter().map(|text| match &request.wish {
        _ if text == "boom" => Err(IndexError::of(ErrorKind::IllegalStateException, "boom")),
        Wish::Facts => {
            let kind = match &*request.model {
                "dense" => "TEXT_EMBEDDING",
                _ => "SPARSE_ENCODING",
            };
            let name = format!("the {} one", request.model);
            Ok(json!({"name": name, "algorithm": "REMOTE", "model_config": {"model_type": kind}}))
        }
        Wish::Vector => Ok(json!([text.len(), 0.5])),
        _ => {
            let words = text.split_whitespace();
            let words = words.map(|word| (word.to_owned(), json!(word.len())));
            Ok(Value::Object(words.collect()))
        }
    });
    answers.collect()
}

type Run = Result<(Value, Vec<Request>), IndexError>;

/// The source of a document with `source` in an index with `properties`, and what the models were asked.
fn run(properties: &Value, source: &Value, target: Option<&dyn Target>) -> Run {
    let plan = Plan::of(&meta(properties)).unwrap();
    let lookup = |_: &str| None;
    let mut models = Models::default();
    let mut asked = Vec::new();
    loop {
        let mut doc = document(source);
        let mut env = Env {
            models: Some(&mut models),
            target,
            ..Env::new(&lookup)
        };
        let ran = plan.run(&mut doc, &mut env);
        if !models.take_wait() {
            ran?;
            let mut ctx = doc.ctx().clone();
            ctx.retain(|name, _| !name.starts_with('_'));
            return Ok((ctx.into(), asked));
        }
        for request in models.requests() {
            let answer = answers(&request);
            if request.wish != Wish::Facts {
                asked.push(request.clone());
            }
            models.answer(request, answer);
        }
    }
}

fn embedded(properties: &Value, source: &Value) -> Result<Value, String> {
    let ran = run(properties, source, None);
    ran.map(|(source, _)| source)
        .map_err(|refused| refused.reason)
}

fn semantic(more: &Value) -> Value {
    let mut field = json!({"type": "semantic", "model_id": "dense"});
    let given = field.as_object_mut().unwrap();
    given.extend(more.as_object().unwrap().clone());
    field
}

#[rstest]
#[case::text(json!({"f": "pump"}), json!({"f": "pump", "f_semantic_info": info("embedding", &json!([4, 0.5]), DENSE)}))]
#[case::empty(json!({"f": ""}), json!({"f": "", "f_semantic_info": info("embedding", &json!([0, 0.5]), DENSE)}))]
#[case::blank(json!({"f": " "}), json!({"f": " ", "f_semantic_info": info("embedding", &json!([1, 0.5]), DENSE)}))]
#[case::null(json!({"f": null}), json!({"f": null}))]
#[case::missing(json!({"k": "x"}), json!({"k": "x"}))]
#[case::embedding_alone(json!({"f_semantic_info": {"embedding": [1, 2]}}), json!({"f_semantic_info": {"embedding": [1, 2]}}))]
#[case::in_an_object(json!({"o": {"f": "pump"}}), json!({"o": {"f": "pump", "v": info("embedding", &json!([4, 0.5]), DENSE)}}))]
#[case::with_dots(json!({"o.f": "pump"}), json!({"o": {"f": "pump", "v": info("embedding", &json!([4, 0.5]), DENSE)}}))]
#[case::in_a_list(
    json!({"o": [{"f": "pump"}, {"x": 1}, {"f": "a"}]}),
    json!({"o": [
        {"f": "pump", "v": info("embedding", &json!([4, 0.5]), DENSE)},
        {"x": 1},
        {"f": "a", "v": info("embedding", &json!([1, 0.5]), DENSE)},
    ]}),
)]
fn the_embedding_stands_beside_the_text(#[case] source: Value, #[case] expected: Value) {
    let inner = semantic(&json!({"semantic_info_field_name": "v"}));
    let properties = json!({"f": semantic(&json!({})), "o": {"properties": {"f": inner}}});
    assert_eq!(embedded(&properties, &source), Ok(expected));
}

/// What a document brings along is replaced.
#[test]
fn an_embedding_that_came_with_the_document_gives_way() {
    let source =
        json!({"f": "pump", "f_semantic_info": {"embedding": [1, 2], "model": {"id": "mine"}}});
    let expected =
        json!({"f": "pump", "f_semantic_info": info("embedding", &json!([4, 0.5]), DENSE)});
    let properties = json!({"f": semantic(&json!({}))});
    assert_eq!(embedded(&properties, &source), Ok(expected));
}

#[rstest]
#[case::list(json!({"f": ["a", "b"]}), "Expect the semantic field at path: f to be a string but found: class java.util.ArrayList.")]
#[case::number(json!({"f": 5}), "Expect the semantic field at path: f to be a string but found: class java.lang.Integer.")]
#[case::boolean(json!({"f": true}), "Expect the semantic field at path: f to be a string but found: class java.lang.Boolean.")]
#[case::object(json!({"f": {"a": 1}}), "Expect the semantic field at path: f to be a string but found: class java.util.HashMap.")]
#[case::model(json!({"f": "boom"}), "boom")]
#[case::no_object(
    json!({"f": "pump", "f_semantic_info": "x"}),
    "cannot set [model] with parent object of type [java.lang.String] as part of path [f_semantic_info.model]"
)]
fn a_document_that_cannot_be_embedded_is_refused(#[case] source: Value, #[case] expected: &str) {
    let properties = json!({"f": semantic(&json!({}))});
    assert_eq!(embedded(&properties, &source), Err(expected.to_owned()));
}

/// OpenSearch refuses an empty text here with `empty docs`.
#[rstest]
#[case::by_default(json!(true), "one two", &["one two"])]
#[case::no_algorithm(json!([]), "one two", &["one two"])]
#[case::delimiter(json!([{"algorithm": "delimiter", "parameters": {"delimiter": "."}}]), "pump one. motor. ", &["pump one.", " motor.", " "])]
#[case::one_after_the_other(
    json!([
        {"algorithm": "delimiter", "parameters": {"delimiter": "."}},
        {"algorithm": "fixed_char_length", "parameters": {"char_limit": 8}},
    ]),
    "a tiny motor. leaks heavily today",
    &["a tiny m", "otor.", " leaks h", "eavily t", "oday"],
)]
#[case::empty(json!(true), "", &[])]
fn a_text_is_cut_into_parts(#[case] chunking: Value, #[case] text: &str, #[case] parts: &[&str]) {
    let properties = json!({"f": semantic(&json!({"chunking": chunking}))});
    let parts = parts
        .iter()
        .map(|part| json!({"text": part, "embedding": [part.len(), 0.5]}));
    let info = info("chunks", &parts.collect(), DENSE);
    let expected = json!({"f": text, "f_semantic_info": info});
    assert_eq!(embedded(&properties, &json!({"f": text})), Ok(expected));
}

/// The weights of `a`, `tiny` and `heavilyheavilyheavily` are 1, 4 and 21.
#[rstest]
#[case::a_tenth_unless_told(json!(null), json!({"tiny": 4.0, "heavilyheavilyheavily": 21.0}))]
#[case::nothing(json!({"prune_type": "none"}), json!({"a": 1.0, "tiny": 4.0, "heavilyheavilyheavily": 21.0}))]
#[case::still_a_tenth(json!({}), json!({"tiny": 4.0, "heavilyheavilyheavily": 21.0}))]
#[case::the_best(json!({"prune_type": "top_k", "prune_ratio": 1}), json!({"heavilyheavilyheavily": 21.0}))]
fn words_that_say_little_are_left_out(#[case] config: Value, #[case] expected: Value) {
    let mut field = semantic(&json!({"model_id": "sparse"}));
    if config.is_object() {
        field["sparse_encoding_config"] = config;
    }
    let text = "a tiny heavilyheavilyheavily";
    let source = embedded(&json!({"f": field}), &json!({"f": text})).unwrap();
    let words: BTreeMap<String, f64> =
        serde_json::from_value(source["f_semantic_info"]["embedding"].clone()).unwrap();
    let expected: BTreeMap<String, f64> = serde_json::from_value(expected).unwrap();
    assert_eq!(words, expected);
    assert_eq!(
        source["f_semantic_info"]["model"],
        info("x", &json!(1), SPARSE)["model"]
    );
}

/// The documents of the index, and how many tokens a text of it may have.
#[derive(Debug)]
struct Stored(Value);

impl Target for Stored {
    fn stored(&self, index: &str, id: &str, _: Option<&str>) -> Option<Map<String, Value>> {
        assert_eq!((index, id), ("logs", "1"));
        self.0.as_object().cloned()
    }

    fn by_number(&self, _: &str) -> Vec<String> {
        Vec::new()
    }

    fn max_tokens(&self, _: &str) -> usize {
        100
    }
}

#[rstest]
#[case::same_text(json!({}), json!({}), 0)]
#[case::other_text(json!({}), json!({"f": "motor"}), 1)]
#[case::other_model(json!({}), json!({"f_semantic_info": info("embedding", &json!([9]), SPARSE)}), 1)]
#[case::nothing_there(json!({}), json!({"f_semantic_info": null}), 1)]
#[case::same_parts(json!({"chunking": true}), json!({"f_semantic_info": info("chunks", &json!([{"text": "pump", "embedding": [9]}]), DENSE)}), 0)]
#[case::other_parts(json!({"chunking": true}), json!({"f_semantic_info": info("chunks", &json!([{"text": "pu"}, {"text": "mp"}]), DENSE)}), 1)]
#[case::not_told_to(json!({"skip_existing_embedding": false}), json!({}), 1)]
fn a_text_that_did_not_change_keeps_its_embedding(
    #[case] params: Value,
    #[case] stored: Value,
    #[case] asked: usize,
) {
    let mut field = semantic(&json!({"skip_existing_embedding": true}));
    let given = field.as_object_mut().unwrap();
    given.extend(params.as_object().unwrap().clone());
    let mut before = json!({"f": "pump", "f_semantic_info": info("embedding", &json!([9]), DENSE)});
    let changes = before.as_object_mut().unwrap();
    changes.extend(stored.as_object().unwrap().clone());
    let target = Stored(before.clone());
    let source = json!({"f": "pump", "k": 1});
    let (source, requests) = run(&json!({"f": field}), &source, Some(&target)).unwrap();
    assert_eq!(requests.len(), asked, "{requests:?}");
    let is_kept = source["f_semantic_info"] == before["f_semantic_info"];
    assert_eq!(is_kept, asked == 0, "{source}");
}

/// Both models are asked before either answers.
#[test]
fn fields_are_asked_together() {
    let other = semantic(&json!({"model_id": "sparse"}));
    let properties = json!({"a": semantic(&json!({})), "b": semantic(&json!({})), "c": other});
    let source = json!({"a": "one", "b": "two", "c": "three"});
    let (_, asked) = run(&properties, &source, None).unwrap();
    let asked = asked
        .into_iter()
        .map(|request| (request.model, request.texts.join(" ")));
    let asked: BTreeMap<String, String> = asked.collect();
    let expected = [("dense", "one two"), ("sparse", "three")];
    let expected = expected.map(|(model, texts)| (model.to_owned(), texts.to_owned()));
    assert_eq!(asked, BTreeMap::from(expected));
}

#[test]
fn an_index_without_such_fields_has_no_plan() {
    assert!(Plan::of(&meta(&json!({"f": {"type": "text"}}))).is_none());
}
