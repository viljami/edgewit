//! The archive of a model that a client sent in chunks (ADR 0374). The chunks are documents of an index, as in OpenSearch,
//! so every node of a cluster can put the archive together, also one that joined later.

use std::path::Path;

use axum::http::Method;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use edgewit_ml::Refusal;
use serde_json::{Value, json};

use super::download::Sink;
use crate::{
    internal::{self, Failed, send},
    node::Node,
    sm_jobs::encode,
};

/// The index of the chunks.
const CHUNKS: &str = ".plugins-ml-model-chunk";

fn refused(failed: &Failed) -> Refusal {
    let status = if failed.status == 0 {
        500
    } else {
        failed.status
    };
    Refusal::status(
        status,
        format!("the chunks of the model: {}", failed.reason),
    )
}

fn path(id: &str, number: u32) -> String {
    format!("/{CHUNKS}/_doc/{}", encode(&format!("{id}_{number}")))
}

/// Keeps chunk `number` of the model `id`, in place of any that is there.
///
/// # Errors
///
/// It cannot be written.
pub(in crate::ml) async fn put(
    node: &Node,
    id: &str,
    number: u32,
    bytes: &[u8],
) -> Result<(), Refusal> {
    let api = node.api.get().map_err(|failed| refused(&failed))?;
    let kept = async {
        let there = send(api.clone(), Method::HEAD, &format!("/{CHUNKS}"), None).await;
        if there.is_err() {
            let mappings = json!({"dynamic": false, "properties": {
                "model_id": {"type": "keyword"},
                "chunk_number": {"type": "integer"},
                "model_content": {"type": "binary"},
            }});
            let settings = json!({"index.hidden": true});
            internal::create_index(&api, CHUNKS, settings, &mappings).await?;
        }
        let chunk = json!({
            "model_id": id, "chunk_number": number, "model_content": STANDARD.encode(bytes),
        });
        let path = path(id, number) + "?refresh=true";
        send(api.clone(), Method::PUT, &path, Some(&chunk)).await
    };
    kept.await.map(drop).map_err(|failed| refused(&failed))
}

/// Writes the `total` chunks of the model `id` one after another into the file `to`, at most `most` bytes, and gives its
/// size and its SHA-256.
///
/// # Errors
///
/// One of them is missing or cannot be read.
pub(super) async fn gather(
    node: &Node,
    (id, total): (&str, u32),
    to: &Path,
    most: u64,
) -> Result<(u64, String), Refusal> {
    let api = node.api.get().map_err(|failed| refused(&failed))?;
    let mut sink = Sink::create(to, most)?;
    for number in 0..total {
        let found = send(api.clone(), Method::GET, &path(id, number), None).await;
        let found = found.map_err(|failed| match failed.status {
            404 => Refusal::bad(format!("chunk {number} of the model was not uploaded")),
            _ => refused(&failed),
        })?;
        let content = found["_source"]["model_content"].as_str();
        let bytes = STANDARD.decode(content.unwrap_or_default());
        let bytes = bytes.map_err(|_| Refusal::bad(format!("chunk {number} is damaged")))?;
        sink.write(&bytes)?;
    }
    Ok(sink.finish())
}

/// Removes the chunks of the model `id`, which is gone.
pub(in crate::ml) async fn forget(node: &Node, id: &str) {
    let removed = async {
        let path = format!("/{CHUNKS}/_delete_by_query?conflicts=proceed&refresh=true");
        let query: Value = json!({"query": {"term": {"model_id": id}}});
        send(node.api.get()?, Method::POST, &path, Some(&query)).await
    };
    // Without an index no chunk was ever sent.
    if let Err(failed) = removed.await
        && failed.status != 404
    {
        tracing::warn!("the chunks of a model that is gone stay: {}", failed.reason);
    }
}
