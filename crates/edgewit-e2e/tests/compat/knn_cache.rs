//! `_plugins/_knn/warmup` and `_plugins/_knn/clear_cache` (ADR 0363). The indices hold no graph that OpenSearch would
//! load, so both servers only answer how many copies they went through.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    call::call,
    index::{delete_index_quietly, put_index, unique_name},
    shapes::refusal,
};

/// Makes `ID-a` and `ID-b` with vectors and `ID-plain` without, and answers `ID`.
async fn indices() -> String {
    let id = unique_name("knncache");
    let vector = json!({
        "type": "knn_vector", "dimension": 2, "method": {"name": "hnsw", "engine": "lucene"}
    });
    for (name, knn, shards) in [("a", true, 1), ("b", true, 3), ("plain", false, 1)] {
        let body = json!({
            "settings": {"number_of_shards": shards, "number_of_replicas": 0, "index.knn": knn},
            "mappings": {"properties": if knn { json!({"v": vector}) } else { json!({}) }}
        });
        let made = put_index(&format!("{id}-{name}"), Some(&body)).await;
        assert!(made.status().is_success());
    }
    id
}

#[rstest]
#[case::one("ID-a")]
#[case::several("ID-a,ID-b")]
#[case::wildcard("ID-b*")]
#[case::without_vectors("ID-plain")]
#[case::some_without("ID-*")]
#[case::excluded("ID-*,-ID-plain")]
#[case::missing("ID-none")]
#[case::nothing_matches("ID-none*")]
#[tokio::test]
async fn vectors_are_warmed_up_and_let_go(#[case] names: &str) {
    let id = indices().await;
    let mut answers = Vec::new();
    for (method, endpoint) in [("GET", "warmup"), ("POST", "clear_cache")] {
        let path = format!("/_plugins/_knn/{endpoint}/{}", names.replace("ID", &id));
        let (status, answer) = call(method, &path, None).await;
        let told = match &answer["_shards"] {
            Value::Null => refusal(&answer).replace(&id, "ID"),
            shards => shards.to_string(),
        };
        answers.push(format!("{endpoint}: {} {told}", status.as_u16()));
    }
    for name in ["a", "b", "plain"] {
        delete_index_quietly(&format!("{id}-{name}")).await;
    }
    let name = names.replace("ID-", "").replace(',', "_").replace('*', "x");
    insta::with_settings!({snapshot_suffix => name}, {
        insta::assert_snapshot!(answers.join("\n"));
    });
}
