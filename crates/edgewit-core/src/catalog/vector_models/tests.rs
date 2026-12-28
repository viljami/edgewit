use serde_json::{Value, json};

use crate::{
    catalog::{Catalog, IndexMeta},
    create_body::CreateBody,
    fields,
    mapping::{FieldType, KnnField},
    vector::{DataType, Space},
    vector_models::Trained,
};

const TRAINED: Trained = Trained {
    dimension: 3,
    data_type: DataType::Float,
    space: Space::InnerProduct,
    sketched: true,
};

/// An index with a field of the model `model` wherever a field can be.
fn index(name: &str, model: &str) -> IndexMeta {
    let field = json!({"type": "knn_vector", "model_id": model});
    let body = json!({
        "settings": {"index.knn": true},
        "mappings": {"properties": {
            "v": field,
            "inner": {"properties": {"v": field}},
            "word": {"type": "keyword", "fields": {"v": field}},
            "text": {"type": "text", "fields": {"v": field}},
        }},
    });
    let parsed = CreateBody::read(body.to_string().as_bytes()).unwrap();
    IndexMeta {
        settings: parsed.settings,
        mappings: parsed.mappings,
        ..IndexMeta::new(name).unwrap()
    }
}

fn field(meta: &IndexMeta, path: &str) -> KnnField {
    match fields::lookup(&meta.mappings, path) {
        Some(FieldType::Knn(field)) => KnnField::clone(field),
        other => panic!("{path}: {other:?}"),
    }
}

/// What the vectors of each field of the index `name` are.
fn dimensions(catalog: &Catalog, name: &str) -> Vec<usize> {
    let meta = catalog.get(name).unwrap();
    let paths = ["v", "inner.v", "word.v", "text.v"];
    paths
        .iter()
        .map(|path| field(&meta, path).dimension())
        .collect()
}

#[test]
fn fields_take_what_their_model_gives_once_it_is_there() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.create(index("before", "m")).unwrap();
    catalog.create(index("other", "o")).unwrap();
    let waiting = field(&catalog.get("before").unwrap(), "v");
    let refused = waiting.read("v", &json!([1, 2, 3])).unwrap_err();
    assert_eq!(refused.cause.reason, "Model ID 'm' is not created.");
    assert_eq!(refused.shown.as_deref(), Some("[1, 2, 3]"));

    catalog.put_vector_model("m", TRAINED).unwrap();
    catalog.create(index("after", "m")).unwrap();
    assert_eq!(dimensions(&catalog, "before"), [3; 4]);
    assert_eq!(dimensions(&catalog, "after"), [3; 4]);
    assert_eq!(dimensions(&catalog, "other"), [0; 4]);
    let ready = field(&catalog.get("after").unwrap(), "v");
    assert_eq!(ready.space(), Space::InnerProduct);
    assert!(ready.is_sketched());
    assert_eq!(ready.read("v", &json!([1, 2, 3])).unwrap(), [1.0, 2.0, 3.0]);

    // A catalog that is opened again knows it too, and shows the fields as they were given.
    let again = Catalog::open(dir.path()).unwrap();
    assert_eq!(dimensions(&again, "before"), [3; 4]);
    again.create(index("later", "m")).unwrap();
    assert_eq!(dimensions(&again, "later"), [3; 4]);
    let shown = again.get("before").unwrap().mappings.render();
    let given = json!({"type": "knn_vector", "model_id": "m"});
    assert_eq!(shown["properties"]["v"], given);
}

#[test]
fn a_model_that_a_field_names_stays() {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Catalog::open(dir.path()).unwrap();
    catalog.put_vector_model("m", TRAINED).unwrap();
    catalog.create(index("of-another-model", "o")).unwrap();
    for at in ["v", "inner.v", "word.v", "text.v"] {
        let mut meta = index("users", "m");
        let mut only = json!({"type": "knn_vector", "model_id": "m"});
        let (outer, inner) = at.split_once('.').unwrap_or(("v", ""));
        match outer {
            "inner" => only = json!({"properties": {inner: only}}),
            "word" => only = json!({"type": "keyword", "fields": {inner: only}}),
            "text" => only = json!({"type": "text", "fields": {inner: only}}),
            _ => {}
        }
        let body: Value =
            json!({"mappings": {"properties": {outer: only}}, "settings": {"index.knn": true}});
        meta.mappings = CreateBody::read(body.to_string().as_bytes())
            .unwrap()
            .mappings;
        catalog.create(meta).unwrap();
        assert_eq!(catalog.remove_vector_model("m").unwrap(), ["users"], "{at}");
        catalog.delete(&["users".to_owned()]).unwrap();
    }

    assert!(catalog.remove_vector_model("m").unwrap().is_empty());
    catalog.create(index("late", "m")).unwrap();
    assert_eq!(dimensions(&catalog, "late"), [0; 4]);
}
