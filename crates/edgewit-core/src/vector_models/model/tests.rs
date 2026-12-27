use serde_json::{Value, json};

use super::{Model, State, shown};
use crate::{
    vector::{DataType, Space},
    vector_models::{Trained, Training},
};

fn training(more: &Value) -> Training {
    let mut body = json!({"training_index": "train", "training_field": "v", "dimension": 4, "description": "first"});
    for (name, value) in more.as_object().unwrap() {
        body[name] = value.clone();
    }
    Training::read(&body).unwrap()
}

fn model<'a>(training: &'a Training, failure: Option<&str>) -> Model<'a> {
    Model {
        id: "m",
        training,
        failure: failure.map(str::to_owned),
        timestamp: "2026-12-27T18:08:55.980121858Z".to_owned(),
        node: "n",
        version: "3.10.1",
    }
}

#[test]
fn a_model_is_kept_and_shown_like_opensearchs() {
    let training = training(&json!({"mode": "on_disk", "space_type": "innerproduct"}));
    let model = model(&training, None);
    assert_eq!(model.state(), State::Created);
    let trained = Trained {
        dimension: 4,
        data_type: DataType::Float,
        space: Space::InnerProduct,
        sketched: true,
    };
    assert_eq!(model.trained(), trained);

    let document = model.document();
    assert_eq!(document["data_type"], "FLOAT");
    assert!(document["model_definition"].is_string());
    let encoder = json!({"name": "sq", "parameters": {"bits": 1}});
    let expected = json!({
        "model_id": "m", "model_blob": "", "state": "created", "timestamp": "2026-12-27T18:08:55.980121858Z",
        "description": "first", "error": "", "space_type": "innerproduct", "dimension": 4, "engine": "faiss",
        "training_node_assignment": "n", "data_type": "float", "mode": "on_disk", "compression_level": "32x",
        "model_definition": {"name": "ivf", "parameters": {"nlist": 4, "nprobes": 1, "encoder": encoder}},
        "model_version": "3.10.1",
    });
    assert_eq!(shown(document.clone()), expected);
}

#[test]
fn a_failed_model_says_why() {
    let training = training(&json!({
        "mode": "in_memory",
        "method": {"name": "ivf", "parameters": {"encoder": {"name": "pq"}}},
    }));
    let model = model(&training, Some("too few"));
    assert_eq!(model.state(), State::Failed);
    let document = model.document();
    assert_eq!(document["state"], "failed");
    assert_eq!(document["error"], "too few");
    assert_eq!(document["mode"], "in_memory");
    // Nobody knows what this one saves.
    assert_eq!(document.get("compression_level"), None);
}
