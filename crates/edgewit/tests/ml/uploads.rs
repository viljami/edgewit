//! Models that a client sends in chunks (ADR 0374), with the answers of OpenSearch 3.10.1.

use std::time::Duration;

use axum::body::Bytes;
use axum_test::TestServer;
use edgewit_objectstore::s3::sign::sha256_hex;
use rstest::{fixture, rstest};
use serde_json::{Value, json};

use crate::{
    MODELS,
    local::{archives, node},
    setup::{App, reason},
};

/// How many bytes a chunk has here.
const CHUNK: usize = 7000;

#[fixture]
async fn open(#[future(awt)] node: App) -> App {
    let settings =
        json!({"persistent": {"plugins.ml_commons.allow_registering_model_via_local_file": true}});
    node.done("PUT /_cluster/settings", settings).await;
    node
}

fn archive() -> Vec<u8> {
    std::fs::read(archives().join("bert-onnx.zip")).expect("an archive")
}

/// The description of a model with the hash `hash`, whose archive has two chunks.
fn meta(hash: &str) -> Value {
    json!({"name": "m", "model_id": "m", "version": "1", "model_format": "ONNX",
        "function_name": "text_embedding", "model_content_hash_value": hash,
        "model_content_size_in_bytes": archive().len(), "total_chunks": 2,
        "model_config": {"model_type": "bert", "embedding_dimension": 8, "framework_type": "sentence_transformers"}})
}

async fn send(server: &TestServer, path: &str, chunk: &[u8]) -> (u16, Value) {
    let request = server.post(&format!("{MODELS}/{path}"));
    let answer = request.bytes(Bytes::copy_from_slice(chunk)).await;
    let body = serde_json::from_str(&answer.text()).expect("JSON");
    (answer.status_code().as_u16(), body)
}

fn hash() -> String {
    sha256_hex(&archive())
}

#[rstest]
#[case::new_names("_register_meta", "upload_chunk")]
#[case::old_names("meta", "chunk")]
#[tokio::test]
async fn a_model_comes_in_chunks(
    #[future(awt)] open: App,
    #[case] announce: &str,
    #[case] chunk: &str,
) {
    let meta = meta(&hash());
    let made = open.done(&format!("POST {MODELS}/{announce}"), meta).await;
    assert_eq!(made, json!({"model_id": "m", "status": "CREATED"}));
    let state = async || open.seen(&format!("{MODELS}/m")).await["model_state"].clone();
    assert_eq!(state().await, "REGISTERING");
    for (number, bytes) in archive().chunks(CHUNK).enumerate() {
        assert_eq!(state().await, "REGISTERING");
        let sent = send(&open.server, &format!("m/{chunk}/{number}"), bytes).await;
        assert_eq!(sent, (200, json!({"status": "Uploaded"})));
    }
    assert_eq!(state().await, "REGISTERED");
    assert_eq!(open.deployed("m").await["state"], "COMPLETED");
    let texts = json!({"text_docs": ["hello"]});
    let answer = open.done(&format!("POST {MODELS}/m/_predict"), texts).await;
    let vector = &answer["inference_results"][0]["output"][0]["data"];
    assert_eq!(vector.as_array().map(Vec::len), Some(8));
}

#[rstest]
#[tokio::test]
async fn another_archive_than_announced_does_not_run(#[future(awt)] open: App) {
    let meta = meta(&"0".repeat(64));
    open.done(&format!("POST {MODELS}/_register_meta"), meta)
        .await;
    for (number, bytes) in archive().chunks(CHUNK).enumerate() {
        send(&open.server, &format!("m/upload_chunk/{number}"), bytes).await;
    }
    let task = open.deployed("m").await;
    assert_eq!(task["state"], "FAILED", "{task}");
    assert!(
        task["error"].to_string().contains("model content changed"),
        "{task}"
    );
}

#[rstest]
#[tokio::test]
async fn a_model_with_a_missing_chunk_does_not_run(#[future(awt)] open: App) {
    let meta = meta(&hash());
    open.done(&format!("POST {MODELS}/_register_meta"), meta)
        .await;
    let archive = archive();
    send(&open.server, "m/upload_chunk/1", &archive[CHUNK..]).await;
    let task = open.deployed("m").await;
    assert_eq!(task["state"], "FAILED", "{task}");
}

#[rstest]
#[tokio::test]
async fn the_chunks_go_with_the_model(#[future(awt)] open: App) {
    let announce = format!("POST {MODELS}/_register_meta");
    open.done(&announce, meta(&"0".repeat(64))).await;
    send(&open.server, "m/upload_chunk/0", b"x").await;
    let count = async || open.seen("/.plugins-ml-model-chunk/_count").await["count"].clone();
    assert_eq!(count().await, 1);
    let (status, _) = open.call(&format!("DELETE {MODELS}/m"), None).await;
    assert_eq!(status, 200);
    // They go after the answer.
    for _ in 0..500 {
        if count().await == 0 {
            return;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }
    panic!("the chunks stay");
}

#[rstest]
#[tokio::test]
async fn a_chunk_that_does_not_fit_is_refused(#[future(awt)] open: App) {
    let announce = format!("POST {MODELS}/_register_meta");
    open.done(&announce, meta(&"0".repeat(64))).await;
    for (path, chunk, status, why) in [
        (
            "m/upload_chunk/2",
            "x",
            500,
            "Chunk number exceeds total chunks",
        ),
        ("m/upload_chunk/0", "", 500, "Chunk size either 0 or null"),
        ("m/upload_chunk/x", "x", 400, "For input string: \"x\""),
        ("nope/chunk/0", "x", 500, "Failed to find model"),
    ] {
        let (found, answer) = send(&open.server, path, chunk.as_bytes()).await;
        assert_eq!((found, reason(&answer)), (status, why), "{path}");
    }
    let (status, answer) = open.call(&announce, None).await;
    let why = "Model meta request has empty body";
    assert_eq!((status, reason(&answer)), (500, why));
}

#[rstest]
#[tokio::test]
async fn nothing_is_taken_until_the_cluster_lets_clients_send(#[future(awt)] node: App) {
    let announce = format!("POST {MODELS}/_register_meta");
    let (first, _) = node.call(&announce, Some(meta("0"))).await;
    let (second, answer) = send(&node.server, "m/upload_chunk/0", b"x").await;
    assert_eq!((first, second), (400, 400));
    assert!(reason(&answer).contains("allow_registering_model_via_local_file"));
}
