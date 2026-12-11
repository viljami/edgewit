//! The crash test (spec §3 proof): writers stream index, update and delete operations while the container is
//! `kill -9`ed at random points; after each restart every acknowledged document must be present with its last
//! acknowledged `_source`, and every deleted one absent (D1, D2, D4).

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
};

use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};

use crate::node::{Node, random_delay};

const WRITERS: usize = 4;
const IDS_PER_WRITER: u64 = 25;
const KILLS: u32 = 20;

/// What clients were told about one id: the acknowledged `_source` (`None`: absent), and while a request is in flight
/// the two states it moves between.
#[derive(Debug, Clone, Default)]
struct IdState {
    acknowledged: Option<Value>,
    in_flight: Option<(Option<Value>, Option<Value>)>,
}

type Model = Arc<Mutex<BTreeMap<String, IdState>>>;

/// One operation: method, path suffix, body, and the `_source` it leaves behind.
fn operation(
    id: &str,
    seq: u64,
    current: Option<&Value>,
) -> (Method, String, Option<Value>, Option<Value>) {
    match seq % 5 {
        0 => (Method::DELETE, format!("_doc/{id}"), None, None),
        1 | 2 => {
            let mut after = current.cloned().unwrap_or_else(|| json!({}));
            after["n"] = json!(seq);
            let body = json!({"doc": {"n": seq}, "doc_as_upsert": true});
            (
                Method::POST,
                format!("_update/{id}"),
                Some(body),
                Some(after),
            )
        }
        _ => {
            let doc = json!({"k": format!("{id}-{seq}"), "n": seq});
            (
                Method::PUT,
                format!("_doc/{id}"),
                Some(doc.clone()),
                Some(doc),
            )
        }
    }
}

/// Writes to its own ids, one request at a time, until a request fails (the container went down).
async fn writer(client: Client, base: String, writer: usize, round: u32, model: Model) {
    for seq in u64::from(round) * 1000.. {
        let id = format!("w{writer}-{}", seq.wrapping_mul(7) % IDS_PER_WRITER);
        let current = model.lock().unwrap().get(&id).cloned().unwrap_or_default();
        let (method, path, body, after) = operation(&id, seq, current.acknowledged.as_ref());
        model
            .lock()
            .unwrap()
            .entry(id.clone())
            .or_default()
            .in_flight = Some((current.acknowledged.clone(), after.clone()));
        let mut request = client.request(method, format!("{base}/docs/{path}"));
        if let Some(body) = &body {
            request = request.json(body);
        }
        let acknowledged = match request.send().await {
            Ok(response) => {
                let status = response.status();
                status.is_success() || (status == StatusCode::NOT_FOUND && after.is_none())
            }
            Err(_) => false,
        };
        if !acknowledged {
            return;
        }
        let mut model = model.lock().unwrap();
        let state = model.entry(id).or_default();
        state.acknowledged = after;
        state.in_flight = None;
    }
}

/// The `_source` of `id` on the node, or `None` when it is absent.
async fn stored(node: &Node, id: &str) -> Option<Value> {
    let (status, body) = node
        .send(Method::GET, &format!("/docs/_doc/{id}"), None)
        .await;
    match status {
        StatusCode::OK => Some(body["_source"].clone()),
        StatusCode::NOT_FOUND => None,
        other => panic!("GET /docs/_doc/{id}: {other} {body}"),
    }
}

#[tokio::test]
async fn acknowledged_documents_survive_repeated_kill_9() {
    let mut node = Node::start("docs-crash").await;
    let mappings = json!({"dynamic": "strict", "properties": {"k": {"type": "keyword"}, "n": {"type": "long"}}});
    node.ok(Method::PUT, "/docs", Some(&json!({"mappings": mappings})))
        .await;
    let model: Model = Arc::default();
    let mut checked = 0;

    for round in 0..KILLS {
        let tasks: Vec<_> = (0..WRITERS)
            .map(|w| {
                tokio::spawn(writer(
                    node.client.clone(),
                    node.base.clone(),
                    w,
                    round,
                    model.clone(),
                ))
            })
            .collect();
        tokio::time::sleep(random_delay()).await;
        node.container.docker("kill", &["--signal", "KILL"]).await;
        for task in tasks {
            task.abort();
            let _ = task.await;
        }
        node.container.docker("start", &[]).await;
        node.wait_until_up().await;

        let snapshot = model.lock().unwrap().clone();
        for (id, state) in snapshot {
            let actual = stored(&node, &id).await;
            if let Some((before, after)) = state.in_flight {
                assert!(
                    actual == before || actual == after,
                    "{id} in flight at kill {round}: {actual:?} is neither {before:?} nor {after:?}"
                );
                let mut model = model.lock().unwrap();
                let state = model.entry(id).or_default();
                state.acknowledged = actual;
                state.in_flight = None;
            } else {
                assert_eq!(actual, state.acknowledged, "{id} after kill {round}");
                checked += 1;
            }
        }
    }
    assert!(
        checked > 100,
        "only {checked} acknowledged states were checked"
    );
}
