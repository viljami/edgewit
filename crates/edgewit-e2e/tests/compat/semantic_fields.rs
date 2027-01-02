//! The field type `semantic` as far as it goes without a model (ADR 0510): which mappings are refused, and which searches.
//! What models do is in `crates/edgewit/tests/ml/semantic.rs`.

use serde_json::{Value, json};

use crate::{
    index::{delete_index_quietly, unique_name},
    stored_scripts::answers,
};

fn with(fields: &Value) -> Value {
    json!({"settings": {"index.knn": true}, "mappings": {"properties": fields}})
}

fn semantic(mut params: Value) -> Value {
    params["type"] = "semantic".into();
    params
}

#[tokio::test]
async fn a_semantic_field_needs_a_model() {
    let prefix = unique_name("semantic");
    let none = json!({});
    let fields = [
        json!({"f": semantic(none.clone())}),
        json!({"f": semantic(json!({"model_id": null}))}),
        json!({"f": semantic(json!({"model_id": ""}))}),
        json!({"f": semantic(json!({"model_id": 5}))}),
        json!({"f": semantic(json!({"semantic_info_field_name": "a.b"}))}),
        json!({"f": semantic(json!({"model_id": "m", "semantic_info_field_name": ""}))}),
        json!({"a": semantic(none.clone()), "o": {"properties": {"b": semantic(none.clone())}}}),
        json!({"f": semantic(json!({"model_selection": {}}))}),
        json!({"f": semantic(json!({"model_selection": {"model_type": "dense", "language_option": "multilingual"}}))}),
        json!({"f": semantic(json!({"model_selection": {"a": 1}}))}),
        json!({"f": semantic(json!({"model_selection": 3}))}),
    ];
    let mut requests: Vec<(&str, &str, Option<Value>)> = fields
        .into_iter()
        .map(|fields| ("PUT", "/P-a", Some(with(&fields))))
        .collect();
    let field = json!({"properties": {"f": semantic(none)}});
    let template = json!({"index_patterns": ["P-x*"], "template": {"mappings": field}});
    requests.extend([
        (
            "PUT",
            "/P-b",
            Some(with(&json!({"k": {"type": "keyword"}}))),
        ),
        ("PUT", "/P-b/_mapping", Some(field.clone())),
        ("PUT", "/_index_template/P-t", Some(template)),
        (
            "PUT",
            "/_component_template/P-t",
            Some(json!({"template": {"mappings": field}})),
        ),
    ]);
    let shown = answers(&prefix, &requests).await;
    delete_index_quietly(&format!("{prefix}-b")).await;
    insta::assert_json_snapshot!("a_semantic_field_needs_a_model", shown);
}

/// Without such a field, a query has to name its model.
#[tokio::test]
async fn a_neural_query_looks_at_the_field() {
    let prefix = unique_name("semantic-q");
    let fields = json!({
        "k": {"type": "keyword"}, "t": {"type": "text"},
        "v": {"type": "knn_vector", "dimension": 2, "method": {"name": "hnsw", "engine": "lucene"}},
    });
    let asks = |field: &str, more: Value| {
        let mut params = json!({"query_text": "x"});
        for (name, value) in more.as_object().into_iter().flatten() {
            params[name] = value.clone();
        }
        Some(json!({"query": {"neural": {field: params}}}))
    };
    let search = |body| ("POST", "/P-a/_search", body);
    let requests = [
        ("PUT", "/P-a", Some(with(&fields))),
        search(asks("k", json!({}))),
        search(asks("t", json!({"model_id": "m"}))),
        search(asks("v", json!({}))),
        search(asks("none", json!({}))),
        search(asks("v", json!({"query_tokens": {"a": "x"}}))),
        search(asks("v", json!({"query_tokens": {"a": 1}}))),
    ];
    let shown = answers(&prefix, &requests).await;
    delete_index_quietly(&format!("{prefix}-a")).await;
    // OpenSearch has the types in a `Set.of`, whose order changes whenever its JVM starts.
    let shown = json!(shown).to_string();
    let shown = shown.replace("[knn_vector,semantic]", "[semantic,knn_vector]");
    let shown: Value = serde_json::from_str(&shown).expect("JSON");
    insta::assert_json_snapshot!("a_neural_query_looks_at_the_field", shown);
}

#[tokio::test]
async fn how_many_documents_are_embedded_together() {
    let prefix = unique_name("semantic-b");
    let size = |size: Value| json!({"index.neural_search.semantic_ingest_batch_size": size});
    let requests = [
        ("PUT", "/P-a", Some(json!({"settings": size(json!(5))}))),
        ("PUT", "/P-a/_settings", Some(size(json!(100)))),
        ("PUT", "/P-a/_settings", Some(size(json!(0)))),
        ("PUT", "/P-a/_settings", Some(size(json!(101)))),
        ("PUT", "/P-a/_settings", Some(size(json!("x")))),
        (
            "GET",
            "/P-a/_settings/index.neural*?flat_settings=true",
            None,
        ),
    ];
    let shown = answers(&prefix, &requests).await;
    delete_index_quietly(&format!("{prefix}-a")).await;
    insta::assert_json_snapshot!("how_many_documents_are_embedded_together", shown);
}
