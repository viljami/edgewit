//! Models that a client sends in chunks (ADR 0374): any node takes a chunk, and every node runs the model.

use edgewit_objectstore::s3::sign::sha256_hex;
use http::{HeaderMap, HeaderValue, Method, StatusCode, header::CONTENT_TYPE};
use serde_json::{Value, json};

use super::{Cluster, SETTLE};

const ARCHIVE: &[u8] = include_bytes!("../../../edgewit-encoder/tests/files/bert-onnx.zip");

#[tokio::test(flavor = "multi_thread")]
async fn a_model_sent_in_chunks_runs_on_every_node() {
    let vars = [("EDGEWIT_ML__MODEL_MEMORY_MB".to_owned(), "1".to_owned())];
    let cluster = Cluster::start_with(|_| vars.to_vec()).await;
    let done = async |at: usize, method, path: &str, body: Vec<u8>| {
        let address = cluster.nodes[at].http.to_string();
        let headers =
            HeaderMap::from_iter([(CONTENT_TYPE, HeaderValue::from_static("application/json"))]);
        let sent = cluster
            .client
            .send(&address, method, path, &headers, body.into(), SETTLE);
        let Ok(answer) = sent.await else {
            panic!("{path}: no answer")
        };
        let text = String::from_utf8_lossy(&answer.body).into_owned();
        let status = answer.status;
        assert_eq!(status, StatusCode::OK, "{path}: {text}");
        serde_json::from_str::<Value>(&text).expect("JSON")
    };
    let settings = json!({"persistent": {
        "plugins.ml_commons.allow_registering_model_via_local_file": true,
    }});
    let settings = settings.to_string().into_bytes();
    done(0, Method::PUT, "/_cluster/settings", settings).await;
    let chunks: Vec<&[u8]> = ARCHIVE.chunks(5000).collect();
    let meta = json!({"name": "m", "model_id": "m", "version": "1", "model_format": "ONNX",
        "function_name": "text_embedding", "model_content_hash_value": sha256_hex(ARCHIVE),
        "model_content_size_in_bytes": ARCHIVE.len(), "total_chunks": chunks.len(),
        "model_config": {"model_type": "bert", "embedding_dimension": 8, "framework_type": "huggingface_transformers"}});
    let announce = "/_plugins/_ml/models/_register_meta";
    done(1, Method::POST, announce, meta.to_string().into_bytes()).await;
    let one = "/_plugins/_ml/models/m";
    let nodes = cluster.nodes.len();
    for at in 0..nodes {
        cluster
            .wait(at, one, |model| model["model_state"] == "REGISTERING")
            .await;
    }
    for (number, chunk) in chunks.iter().enumerate() {
        let path = format!("{one}/upload_chunk/{number}");
        done(number % nodes, Method::POST, &path, chunk.to_vec()).await;
    }
    cluster
        .wait(0, one, |model| model["model_state"] == "REGISTERED")
        .await;
    done(0, Method::POST, &format!("{one}/_deploy"), Vec::new()).await;
    let mut vectors = Vec::new();
    for at in 0..nodes {
        cluster
            .wait(at, one, |model| model["model_state"] == "DEPLOYED")
            .await;
        let texts = json!({"text_docs": ["motor too hot"]}).to_string();
        let path = format!("{one}/_predict");
        let answer = done(at, Method::POST, &path, texts.into_bytes()).await;
        vectors.push(answer["inference_results"][0]["output"][0]["data"].clone());
    }
    assert_eq!(vectors[0].as_array().map(Vec::len), Some(8));
    assert!(vectors.iter().all(|vector| *vector == vectors[0]));
}
