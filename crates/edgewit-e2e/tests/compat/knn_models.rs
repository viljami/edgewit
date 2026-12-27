//! `_plugins/_knn/models`: models that are trained with the vectors of an index, and the fields that name them.
//! <https://docs.opensearch.org/3.10/vector-search/api/knn/#train-a-model>

use std::{fmt::Write as _, time::Duration};

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::{call, ok, refused},
    index::{delete_index_quietly, put_index, unique_name},
};

const PATH: &str = "/_plugins/_knn/models";
const ILLEGAL: &str = "illegal_argument_exception";
const INVALID: &str = "validation_exception";
const WRONG: &str = "action_request_validation_exception";

/// OpenSearch trains one model at a time, and refuses others meanwhile. Edgewit lets them wait.
/// The cluster says so, or the node when two trainings reach it at once.
const BUSY: [&str; 2] = [
    "Validation Failed: 1: Cluster does not have capacity to train;",
    "Validation Failed: 1: Unable to run training job: No training capacity on node.;",
];

/// An index with 40 vectors of 4 dimensions in `v`.
async fn vectors() -> String {
    let index = unique_name("train");
    let properties = json!({"v": {"type": "knn_vector", "dimension": 4}, "t": {"type": "text"}});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": properties}});
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    let mut lines = String::new();
    for at in 0..40 {
        let vector = [at % 7, at % 5, at % 3, at];
        writeln!(lines, "{{\"index\": {{}}}}\n{}", json!({"v": vector})).unwrap();
    }
    let written = ok("POST", &format!("/{index}/_bulk?refresh"), Some(&lines)).await;
    assert_eq!(written["errors"], false);
    index
}

/// The answer to a request for the model `id` of the vectors of `index`, with `more`; what is null there is left out.
async fn asked(index: &str, id: &str, more: &Value) -> (u16, Value) {
    let mut body = json!({"training_index": index, "training_field": "v", "dimension": 4});
    body["method"] = json!({"name": "ivf", "engine": "faiss"});
    let fields = body.as_object_mut().unwrap();
    for (name, value) in more.as_object().unwrap() {
        if value.is_null() {
            fields.remove(name);
        } else {
            fields.insert(name.clone(), value.clone());
        }
    }
    let body = body.to_string();
    loop {
        let (status, answer) = call("POST", &format!("{PATH}/{id}/_train"), Some(&body)).await;
        if BUSY.iter().all(|busy| answer["error"]["reason"] != *busy) {
            return (status.as_u16(), answer);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The model `id` of the vectors of `index`, once it is trained or has failed; without what differs each time.
async fn trained(index: &str, id: &str, more: &Value) -> Value {
    let (status, answer) = asked(index, id, more).await;
    assert_eq!((status, &answer), (200, &json!({"model_id": id})));
    loop {
        let mut model = ok("GET", &format!("{PATH}/{id}"), None).await;
        if model["state"] != "training" {
            let fields = model.as_object_mut().unwrap();
            // Edgewit learns nothing, so its models have no content.
            for name in ["model_blob", "timestamp", "training_node_assignment"] {
                assert!(fields.remove(name).unwrap().is_string(), "{name}");
            }
            return model;
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

/// The status of a write to a field with a model. OpenSearch says that a model is `created` a moment before the index
/// knows it, and refuses the write until then.
async fn written(path: &str, document: &str) -> u16 {
    loop {
        let (status, answer) = call("PUT", path, Some(document)).await;
        let why = answer["error"]["caused_by"]["reason"].as_str();
        if !why.is_some_and(|why| why.ends_with("is not created.")) {
            return status.as_u16();
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
}

#[tokio::test]
async fn a_model_is_trained_used_and_deleted() {
    let index = vectors().await;
    let id = unique_name("model");
    let path = format!("{PATH}/{id}");
    let model = trained(&index, &id, &json!({"description": "a model"})).await;
    let flat = json!({"name": "flat", "parameters": {}});
    let expected = json!({
        "model_id": id, "state": "created", "description": "a model", "error": "", "space_type": "l2", "dimension": 4,
        "engine": "faiss", "data_type": "float", "compression_level": "1x", "model_version": "3.10.1",
        "model_definition": {"name": "ivf", "parameters": {"nlist": 4, "nprobes": 1, "encoder": flat}},
    });
    assert_eq!(model, expected);
    let (status, again) = asked(&index, &id, &json!({})).await;
    let why = format!("Validation Failed: 1: Model with id=\"{id}\" already exists;");
    assert_eq!((status, &again["error"]["reason"]), (400, &json!(why)));

    let body = json!({"query": {"ids": {"values": [id]}}, "_source": ["model_id", "data_type"]});
    let search = format!("{PATH}/_search?size=5");
    let found = ok("POST", &search, Some(&body.to_string())).await;
    assert_eq!(found["hits"]["total"]["value"], 1);
    let hit = &found["hits"]["hits"][0];
    assert_eq!(hit["_index"], ".opensearch-knn-models");
    assert_eq!(
        hit["_source"],
        json!({"model_id": id, "data_type": "FLOAT"})
    );

    let user = unique_name("models");
    let field = json!({"type": "knn_vector", "model_id": id});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": field}}});
    assert!(put_index(&user, Some(&body)).await.status().is_success());
    for (id, first) in [("a", 1), ("b", 5)] {
        let document = json!({"v": [first, 2, 3, 4]}).to_string();
        let write = format!("/{user}/_doc/{id}?refresh");
        assert_eq!(written(&write, &document).await, 201);
    }
    let write = format!("/{user}/_doc/c");
    let (status, short) = call("PUT", &write, Some(r#"{"v": [1, 2]}"#)).await;
    let why = &short["error"]["caused_by"]["reason"];
    let expected = "Vector dimension mismatch. Expected: 4, Given: 2";
    assert_eq!((status.as_u16(), why), (400, &json!(expected)));
    let query = json!({"query": {"knn": {"v": {"vector": [5, 2, 3, 3], "k": 1}}}}).to_string();
    let near = ok("POST", &format!("/{user}/_search"), Some(&query)).await;
    assert_eq!(near["hits"]["hits"][0]["_id"], "b");
    assert_eq!(near["hits"]["hits"][0]["_score"], 0.5);

    let why = format!(
        "Cannot delete model [{id}].  Model is in use by the following indices [{user}], which must be deleted first."
    );
    let in_use = (409, "delete_model_exception".to_owned(), why);
    assert_eq!(refused("DELETE", &path, None).await, in_use);
    delete_index_quietly(&user).await;
    let gone = json!({"model_id": id, "result": "deleted"});
    assert_eq!(ok("DELETE", &path, None).await, gone);
    let missing = |why: String| (404, "resource_not_found_exception".to_owned(), why);
    let why = format!("Model [{id}] does not exist");
    assert_eq!(refused("GET", &path, None).await, missing(why));
    let why = format!("Unable to delete model [{id}]. Model does not exist");
    assert_eq!(refused("DELETE", &path, None).await, missing(why));
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn compression_chooses_the_encoder() {
    let index = vectors().await;
    let sq = |parameters: Value| json!({"name": "sq", "parameters": parameters});
    let fp16 = json!({"bits": 16, "type": "fp16", "clip": false});
    let pq = json!({"name": "pq", "parameters": {"m": 2, "code_size": 2}});
    let coded = json!({"method": {"name": "ivf", "parameters": {"nlist": 2, "encoder": pq}}});
    for (more, encoder, level) in [
        (
            json!({"method": null, "mode": "on_disk"}),
            sq(json!({"bits": 1})),
            "32x",
        ),
        (
            json!({"method": null, "compression_level": "2x"}),
            sq(fp16),
            "2x",
        ),
        (
            json!({"method": null, "compression_level": "16x"}),
            sq(json!({"bits": 2})),
            "16x",
        ),
        (coded, pq.clone(), "32x"),
    ] {
        let id = unique_name("model");
        let model = trained(&index, &id, &more).await;
        assert_eq!(model["state"], "created", "{model}");
        assert_eq!(model["compression_level"], level, "{more}");
        assert_eq!(model["model_definition"]["parameters"]["encoder"], encoder);
        assert_eq!(model.get("mode"), more.get("mode"), "{more}");
        ok("DELETE", &format!("{PATH}/{id}"), None).await;
    }
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn too_few_vectors_make_no_model() {
    let index = vectors().await;
    let id = unique_name("model");
    let more = json!({"max_training_vector_count": 10, "method": {"name": "ivf", "parameters": {"nlist": 30}}});
    let model = trained(&index, &id, &more).await;
    assert_eq!(model["state"], "failed");
    let why =
        "Number of training points (10) should be at least as large as number of clusters (30)";
    assert!(model["error"].as_str().unwrap().contains(why), "{model}");

    // A field may name it, but holds nothing.
    let user = unique_name("models");
    let field = json!({"type": "knn_vector", "model_id": id});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": field}}});
    assert!(put_index(&user, Some(&body)).await.status().is_success());
    let write = format!("/{user}/_doc/a");
    let (status, answer) = call("PUT", &write, Some(r#"{"v": [1, 2, 3, 4]}"#)).await;
    // OpenSearch cannot even read the model, as the error it keeps there has commas.
    assert_eq!(
        (status.as_u16(), &answer["error"]["type"]),
        (400, &json!("mapper_parsing_exception"))
    );
    delete_index_quietly(&user).await;
    ok("DELETE", &format!("{PATH}/{id}"), None).await;

    let pq = json!({"name": "pq", "parameters": {"m": 2, "code_size": 8}});
    let more = json!({"method": {"name": "ivf", "parameters": {"encoder": pq}}});
    let (status, answer) = asked(&index, &id, &more).await;
    let why = "Validation Failed: 1: Number of training points should be greater than 256;";
    assert_eq!((status, &answer["error"]["reason"]), (400, &json!(why)));
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::field(json!({"training_field": "t"}), WRONG, "Validation Failed: 1: Field \"t\" is not of type knn_vector.;")]
#[case::no_field(json!({"training_field": "z"}), WRONG, "Validation Failed: 1: Field \"z\" does not exist.;")]
#[case::no_index(json!({"training_index": "nope"}), WRONG, "Validation Failed: 1: Index \"nope\" does not exist.;")]
#[case::dimension(
    json!({"dimension": 5}), WRONG,
    "Validation Failed: 1: Field \"v\" has dimension 4, which is different from dimension specified in the training request: 5;"
)]
#[case::data_type(
    json!({"data_type": "byte"}), WRONG,
    "Validation Failed: 1: Field \"v\" has data type float, which is different from data type used in the training request: byte;"
)]
#[case::nothing_to_train(
    json!({"method": {"name": "hnsw", "engine": "faiss"}}), WRONG,
    "Validation Failed: 1: Method does not require training.;"
)]
#[case::parameters(
    json!({"method": {"name": "ivf", "parameters": {"nlist": 0, "x": 1}}}), WRONG,
    "Validation Failed: 1: Unknown parameter 'x' found;2: parameter validation failed for Integer parameter [nlist].;"
)]
#[case::encoder(
    json!({"method": {"name": "ivf", "parameters": {"encoder": {"name": "pq", "parameters": {"m": 3}}}}}), WRONG,
    "Validation Failed: 1: parameter validation failed for MethodComponentContext parameter [encoder].;"
)]
#[case::code_size(
    json!({"method": {"name": "ivf", "parameters": {"encoder": {"name": "pq", "parameters": {"m": 2, "code_size": 0}}}}}),
    INVALID, "Validation Failed: 1: parameter validation failed for Integer parameter [code_size].;"
)]
#[case::space(
    json!({"method": {"name": "ivf", "space_type": "linf"}}), WRONG,
    "Validation Failed: 1: \"ivf\" with \"faiss\" configuration does not support space type: \"linf\".;"
)]
#[case::engine(
    json!({"method": {"name": "ivf", "engine": "lucene"}}), INVALID,
    "Validation Failed: 1: Cannot use \"lucene\" engine from training context;"
)]
#[case::method(json!({"method": {"name": "nope"}}), ILLEGAL, "Invalid method name: nope")]
#[case::no_method(
    json!({"method": null}), ILLEGAL,
    "At least \"[method]\", \"[mode]\" or \"[compression_level]\" needs to be set"
)]
#[case::no_dimension(json!({"dimension": null}), ILLEGAL, "Request did not set \"dimension.")]
#[case::unknown(json!({"x": 1}), ILLEGAL, "Unable to parse token. \"x\" is not a valid parameter.")]
#[case::description(json!({"description": "a,b"}), ILLEGAL, "Model description cannot contain any commas: ','")]
#[case::level(
    json!({"method": null, "compression_level": "4x"}), "mapper_parsing_exception",
    "Lucene is the only engine that supports 4x compression"
)]
#[case::large_page(
    json!({"search_size": 10_001}), ILLEGAL,
    "Search size 10001 is invalid. Search size must be between 0 and 10,000"
)]
#[tokio::test]
async fn a_wrong_training_is_refused(#[case] more: Value, #[case] kind: &str, #[case] why: &str) {
    let index = vectors().await;
    let (status, answer) = asked(&index, &unique_name("model"), &more).await;
    delete_index_quietly(&index).await;
    let error = &answer["error"];
    assert_eq!(status, 400, "{answer}");
    assert_eq!(
        (&error["type"], &error["reason"]),
        (&json!(kind), &json!(why))
    );
}

#[rstest]
#[case::nothing("size=0", "size must be between 1 and 1000 inclusive")]
#[case::too_many("size=1001", "size must be between 1 and 1000 inclusive")]
#[case::index("index=x", "request contains an unrecognized parameter: [ index ]")]
#[tokio::test]
async fn a_wrong_search_of_models_is_refused(#[case] query: &str, #[case] why: &str) {
    let expected = (400, ILLEGAL.to_owned(), why.to_owned());
    let path = format!("{PATH}/_search?{query}");
    assert_eq!(refused("GET", &path, None).await, expected);
}

#[rstest]
#[case::node(
    "?preference=nope",
    "{}",
    WRONG,
    "Validation Failed: 1: Preferred node \"nope\" does not exist;"
)]
#[case::no_body("", "", "parse_exception", "request body is required")]
#[tokio::test]
async fn a_wrong_request_is_refused(
    #[case] query: &str,
    #[case] body: &str,
    #[case] kind: &str,
    #[case] why: &str,
) {
    let index = vectors().await;
    let mut body = body.to_owned();
    if !body.is_empty() {
        body = json!({"training_index": index, "training_field": "v", "dimension": 4, "mode": "on_disk"}).to_string();
    }
    let body = Some(body.as_str()).filter(|body| !body.is_empty());
    let answer = refused("POST", &format!("{PATH}/_train{query}"), body).await;
    delete_index_quietly(&index).await;
    assert_eq!(answer, (400, kind.to_owned(), why.to_owned()));
}

#[tokio::test]
async fn a_field_keeps_its_model() {
    let index = unique_name("models");
    let field = json!({"type": "knn_vector", "model_id": "none"});
    let body = json!({"settings": {"index.knn": true}, "mappings": {"properties": {"v": field}}});
    assert!(put_index(&index, Some(&body)).await.status().is_success());
    let path = format!("/{index}/_mapping");
    let shown = ok("GET", &path, None).await;
    assert_eq!(shown[&index]["mappings"]["properties"]["v"], field);
    for (change, why) in [
        (
            json!({"model_id": "other"}),
            "Mapper for [v] conflicts with existing mapper:\n\tCannot update parameter [model_id] from [none] to [other]",
        ),
        (
            json!({"dimension": 4}),
            "mapper [v] cannot be changed from type [knn_vector] to [knn_vector]",
        ),
    ] {
        let mut changed = change;
        changed["type"] = "knn_vector".into();
        let body = json!({"properties": {"v": changed}}).to_string();
        let expected = (400, ILLEGAL.to_owned(), why.to_owned());
        assert_eq!(refused("PUT", &path, Some(&body)).await, expected);
    }
    delete_index_quietly(&index).await;
}
