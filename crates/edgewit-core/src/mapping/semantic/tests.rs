//! `tests/recorded.txt` has on each line what the mapping is about, its properties, and what OpenSearch 3.10.1 answered: the
//! mapping that it then showed, or why it refused it. Its models are named after what they are.

use std::collections::BTreeMap;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Model, request::Fields};
use crate::{
    create_body::CreateBody,
    error::IndexError,
    mapping::{MappingUpdate, Mappings},
};

const RECORDED: &str = include_str!("tests/recorded.txt");

fn models() -> BTreeMap<String, Model> {
    let dense = |space: &str| json!({"model_type": "TEXT_EMBEDDING", "embedding_dimension": 4, "additional_config": {"space_type": space}});
    let models = [
        ("dense", dense("l2")),
        ("cosine", dense("cosinesimil")),
        ("sparse", json!({"model_type": "SPARSE_ENCODING"})),
        (
            "bert",
            json!({"model_type": "bert", "embedding_dimension": 4}),
        ),
        ("bare", Value::Null),
    ];
    let models = models.map(|(id, config)| {
        let shown = json!({"name": id, "algorithm": "REMOTE", "model_config": config});
        (id.to_owned(), Model::read(id, &shown))
    });
    BTreeMap::from(models)
}

fn named(setting: &str) -> Option<String> {
    let model = match setting.strip_prefix("plugins.neural_search.model_selection.model_id.")? {
        "sparse.english" => "sparse",
        "dense.english" | "sparse.multilingual" => "dense",
        _ => return None,
    };
    Some(model.to_owned())
}

/// `properties` with what their `semantic` fields need, as a mapping.
fn completed(properties: &Value, has_settings: bool) -> Result<Value, IndexError> {
    let mut mappings = json!({"properties": properties});
    let named = |setting: &str| named(setting).filter(|_| has_settings);
    let fields = Fields::of(&mut mappings, &named)?;
    fields.complete(&mut mappings, &models())?;
    Ok(mappings)
}

fn said(refused: &IndexError) -> String {
    let said = format!("{}: {}", refused.kind.as_str(), refused.reason);
    let cause = refused.detail.as_ref();
    match cause.and_then(|detail| detail.caused_by.as_ref()) {
        Some(cause) => format!("{said} <- {}", self::said(cause)),
        None => said,
    }
}

/// What a new index with `properties` shows, or why there is none.
fn answer(properties: &Value, has_settings: bool) -> Result<Value, IndexError> {
    let mappings = completed(properties, has_settings)?;
    let body = json!({"settings": {"index.knn": true}, "mappings": mappings});
    Ok(CreateBody::read(body.to_string().as_bytes())?
        .mappings
        .render())
}

#[test]
fn fields_are_read_and_shown_as_opensearch_does() {
    let mut count = 0;
    for line in RECORDED.lines() {
        let parts: Vec<&str> = line.splitn(3, " | ").collect();
        let [name, properties, expected] = parts.as_slice() else {
            panic!("{line}");
        };
        // Only the server asks which models there are.
        if *name == "unknown" {
            continue;
        }
        let properties = serde_json::from_str(properties).unwrap();
        let answer = answer(&properties, name.starts_with("sel "));
        match serde_json::from_str::<Value>(expected) {
            Ok(expected) => assert_eq!(answer.unwrap(), expected, "{name}"),
            Err(_) => assert_eq!(said(&answer.unwrap_err()), *expected, "{name}"),
        }
        count += 1;
    }
    assert_eq!(count, 83);
}

fn mapped(properties: &Value) -> Mappings {
    let mappings = completed(properties, true).unwrap();
    let body = json!({"settings": {"index.knn": true}, "mappings": mappings});
    let body = CreateBody::read(body.to_string().as_bytes());
    body.unwrap().mappings
}

fn semantic(more: &Value) -> Value {
    let mut field = json!({"type": "semantic", "model_id": "sparse"});
    let given = field.as_object_mut().unwrap();
    given.extend(more.as_object().unwrap().clone());
    field
}

/// What OpenSearch says to new properties for an index with the `semantic` field `f`, whose model is `sparse`, and the text `t`.
#[rstest]
#[case::same(json!({"f": semantic(&json!({}))}), None)]
#[case::search_model(json!({"f": semantic(&json!({"search_model_id": "sparse"}))}), None)]
#[case::new_field(json!({"g": semantic(&json!({"model_id": "dense"}))}), None)]
#[case::other_kind_of_model(
    json!({"f": semantic(&json!({"model_id": "dense"}))}),
    Some("illegal_argument_exception: mapper [f_semantic_info.embedding] cannot be changed from type [rank_features] to [knn_vector]"),
)]
#[case::chunking(
    json!({"f": semantic(&json!({"chunking": true}))}),
    Some("illegal_argument_exception: Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter [chunking] from [null] to [true]"),
)]
#[case::raw_type(
    json!({"f": semantic(&json!({"raw_field_type": "keyword"}))}),
    Some("illegal_argument_exception: Failed to update the mapper f because failed to update the delegate mapper for the raw_field_type text due to mapper [f] cannot be changed from type [text] to [keyword] <- illegal_argument_exception: mapper [f] cannot be changed from type [text] to [keyword]"),
)]
#[case::analyzer(
    json!({"f": semantic(&json!({"analyzer": "english"}))}),
    Some("illegal_argument_exception: Failed to update the mapper f because failed to update the delegate mapper for the raw_field_type text due to Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter [analyzer] from [default] to [english] <- illegal_argument_exception: Mapper for [f] conflicts with existing mapper:\n\tCannot update parameter [analyzer] from [default] to [english]"),
)]
#[case::analyzer_of_another_field(
    json!({"f": semantic(&json!({})), "t": {"type": "text", "analyzer": "english"}}),
    Some("illegal_argument_exception: Mapper for [t] conflicts with existing mapper:\n\tCannot update parameter [analyzer] from [default] to [english]"),
)]
#[case::text_made_semantic(
    json!({"t": semantic(&json!({}))}),
    Some("illegal_argument_exception: mapper [t] cannot be changed from type [text] to [semantic]"),
)]
#[case::semantic_made_text(
    json!({"f": {"type": "text"}}),
    Some("illegal_argument_exception: mapper [f] cannot be changed from type [semantic] to [text]"),
)]
fn what_a_field_is_stays(#[case] properties: Value, #[case] refused: Option<&str>) {
    let mut mappings = mapped(&json!({"f": semantic(&json!({})), "t": {"type": "text"}}));
    let update = MappingUpdate::parse(&completed(&properties, true).unwrap()).unwrap();
    let merged = mappings.merge(&update);
    assert_eq!(merged.err().as_ref().map(said).as_deref(), refused);
}

#[test]
fn a_new_search_model_takes_the_place_of_the_old_one() {
    let mut mappings = mapped(&json!({"f": semantic(&json!({"search_model_id": "one"}))}));
    let other = json!({"f": semantic(&json!({"search_model_id": "two"}))});
    let update = MappingUpdate::parse(&completed(&other, true).unwrap()).unwrap();
    mappings.merge(&update).unwrap();
    let field = mappings.semantic("f").unwrap();
    assert_eq!((field.model(), field.search_model()), ("sparse", "two"));
}

/// A model that runs inside the node says what it does by its function.
#[rstest]
#[case::dense("TEXT_EMBEDDING", Ok(true), Ok("TEXT_EMBEDDING"))]
#[case::sparse("SPARSE_ENCODING", Ok(false), Ok("SPARSE_ENCODING"))]
#[case::tokenizer("SPARSE_TOKENIZE", Ok(false), Ok("SPARSE_TOKENIZE"))]
#[case::another(
    "KMEANS",
    Err("The algorithm KMEANS of the model m is not supported in the semantic field."),
    Err("Semantic field cannot support the function name KMEANS with the model id m.")
)]
fn a_local_model(
    #[case] function: &str,
    #[case] is_dense: Result<bool, &str>,
    #[case] kind: Result<&str, &str>,
) {
    let model = Model::read("m", &json!({"name": "n", "algorithm": function}));
    let first = |refused: IndexError| {
        let (first, _) = refused.reason.split_once(". ").unwrap();
        format!("{first}.")
    };
    let found = model.is_dense().map_err(first);
    assert_eq!(found, is_dense.map_err(str::to_owned));
    let found = model.kind().map_err(first);
    assert_eq!(found, kind.map(str::to_owned).map_err(str::to_owned));
}

/// What a remote model needs to have, by the document that gets there when it changed.
#[rstest]
#[case::dense(json!({"model_type": "text_embedding"}), Ok("REMOTE_TEXT_EMBEDDING"))]
#[case::another(
    json!({"model_type": "bert"}),
    Err("Semantic field cannot support the remote model type bert with the model id m. It should be one of [SPARSE_ENCODING,SPARSE_TOKENIZE,TEXT_EMBEDDING].")
)]
#[case::nothing(
    Value::Null,
    Err("Model config is required for the remote model m used for semantic fields.")
)]
fn a_remote_model(#[case] config: Value, #[case] expected: Result<&str, &str>) {
    let shown = json!({"name": "n", "algorithm": "REMOTE", "model_config": config});
    let kind = Model::read("m", &shown).kind();
    match (kind, expected) {
        (Ok(kind), Ok(expected)) => assert_eq!(kind, expected),
        (Err(refused), Err(expected)) => {
            let expected =
                format!("{expected} After updating the model, you must update the semantic field");
            assert!(refused.reason.starts_with(&expected), "{}", refused.reason);
        }
        (kind, _) => panic!("{kind:?}"),
    }
}

#[test]
fn each_model_is_asked_for_once() {
    let mut mappings = json!({"_doc": {"properties": {
        "a": semantic(&json!({})),
        "b": semantic(&json!({"model_id": "dense"})),
        "o": {"properties": {"c": semantic(&json!({}))}},
    }}});
    let fields = Fields::of(&mut mappings, &|_| None).unwrap();
    assert_eq!(fields.models(), ["dense", "sparse"]);
    fields.complete(&mut mappings, &models()).unwrap();
    let inner = &mappings["_doc"]["properties"]["o"]["properties"];
    assert_eq!(
        inner["c_semantic_info"]["properties"]["embedding"],
        json!({"type": "rank_features"})
    );
}
