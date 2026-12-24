//! Term vectors in a cluster (ADR 0227): any node answers for a document, with the counts of the shard that has it.

use http::Method;
use serde_json::{Value, json};

use super::Cluster;

/// `answer` without the time it took.
fn timeless(mut answer: Value) -> Value {
    let documents = match answer.get_mut("docs") {
        Some(Value::Array(documents)) => documents.iter_mut().collect(),
        _ => vec![&mut answer],
    };
    for document in documents {
        document
            .as_object_mut()
            .unwrap()
            .remove("took")
            .unwrap_or_else(|| panic!("no took in {document}"));
    }
    answer
}

#[tokio::test(flavor = "multi_thread")]
async fn every_node_answers_for_every_document() {
    let cluster = Cluster::start().await;
    let call = async |at, method, path: &str, body: &Value| {
        let (status, answer) = cluster
            .call(at, method, path, Some(&body.to_string()))
            .await;
        assert!(status.is_success(), "{path}: {answer}");
        answer
    };
    let index = json!({
        "settings": {"number_of_shards": 5, "number_of_replicas": 0},
        "mappings": {"properties": {"t": {"type": "text"}}},
    });
    call(0, Method::PUT, "/logs", &index).await;
    for id in 0..8 {
        let path = format!("/logs/_doc/{id}?refresh=true");
        call(0, Method::PUT, &path, &json!({"t": format!("fox {id}")})).await;
    }
    let ids: Vec<String> = (0..8).map(|id| id.to_string()).collect();
    let asked = json!({"ids": ids, "parameters": {"fields": ["t"], "term_statistics": true}});

    let expected = timeless(call(0, Method::POST, "/logs/_mtermvectors", &asked).await);
    for (id, document) in ids.iter().zip(expected["docs"].as_array().unwrap()) {
        assert_eq!(document["_id"], *id);
        assert_eq!(document["term_vectors"]["t"]["terms"][id]["doc_freq"], 1);
    }
    let only_asked = json!({"doc": {"t": "fox"}, "field_statistics": false});
    for at in 0..cluster.nodes.len() {
        let several = call(at, Method::GET, "/logs/_mtermvectors", &asked).await;
        assert_eq!(timeless(several), expected, "{at}");
        for method in [Method::GET, Method::POST] {
            let path = "/logs/_termvectors/3?fields=t&term_statistics=true";
            let one = call(at, method, path, &json!({})).await;
            assert_eq!(timeless(one), expected["docs"][3], "{at}");
        }
        let one = call(at, Method::POST, "/logs/_termvectors", &only_asked).await;
        assert_eq!(one["term_vectors"]["t"]["terms"]["fox"]["term_freq"], 1);
    }
}
