//! A stand-in for the central OpenSearch that forwarding (ADR 0129) sends to: `_bulk` with `external_gte` versions, kept
//! in memory. It refuses a document with `"bad": true` as a mapping conflict, and everything while it is down.

use std::{
    collections::{BTreeMap, BTreeSet},
    net::SocketAddr,
    sync::{Arc, Mutex, MutexGuard},
};

use axum::{Router, extract::State, routing::post};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

/// A document's version and source; `None` for a deleted one.
type Stored = (u64, Option<Value>);

#[derive(Debug, Default)]
struct Data {
    down: bool,
    /// Whether the next batch is stored but its answer lost.
    loses_answer: bool,
    documents: BTreeMap<(String, String), Stored>,
    /// How many operations arrived, those of a document sent again included.
    operations: usize,
    /// The `Authorization` of the last request.
    authorization: Option<String>,
    /// That of every batch.
    senders: BTreeSet<String>,
}

#[derive(Debug, Clone)]
pub struct Central {
    data: Arc<Mutex<Data>>,
    pub address: SocketAddr,
}

impl Central {
    pub async fn start() -> Self {
        let data = Arc::new(Mutex::new(Data::default()));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let address = listener.local_addr().expect("an address");
        let app = Router::new()
            .route("/_bulk", post(bulk))
            .with_state(Arc::clone(&data));
        tokio::spawn(async move { axum::serve(listener, app).await });
        Self { data, address }
    }

    fn data(&self) -> MutexGuard<'_, Data> {
        self.data.lock().expect("the data")
    }

    pub fn set_down(&self, down: bool) {
        self.data().down = down;
    }

    /// The next batch is stored, but its answer is lost.
    pub fn lose_an_answer(&self) {
        self.data().loses_answer = true;
    }

    pub fn operations(&self) -> usize {
        self.data().operations
    }

    pub fn authorization(&self) -> Option<String> {
        self.data().authorization.clone()
    }

    /// The `Authorization` of everyone who sent something.
    pub fn senders(&self) -> BTreeSet<String> {
        self.data().senders.clone()
    }

    /// The documents `index` has, by id.
    pub fn documents(&self, index: &str) -> BTreeMap<String, Value> {
        let data = self.data();
        data.documents
            .iter()
            .filter(|((of, _), _)| of == index)
            .filter_map(|((_, id), (_, source))| Some((id.clone(), source.clone()?)))
            .collect()
    }
}

async fn bulk(
    State(data): State<Arc<Mutex<Data>>>,
    headers: HeaderMap,
    body: String,
) -> (StatusCode, String) {
    let mut data = data.lock().expect("the data");
    data.authorization = headers
        .get("authorization")
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned);
    let sender = data.authorization.clone().unwrap_or_default();
    data.senders.insert(sender);
    if data.down {
        return (StatusCode::SERVICE_UNAVAILABLE, String::new());
    }
    let mut lines = body
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).expect("JSON"));
    let mut items = Vec::new();
    while let Some(action) = lines.next() {
        let (kind, meta) = action
            .as_object()
            .and_then(|action| action.iter().next())
            .expect("an action");
        let source = (kind == "index").then(|| lines.next().expect("a source"));
        data.operations += 1;
        assert_eq!(meta["version_type"], "external_gte", "{meta}");
        let version = meta["version"].as_u64().expect("a version");
        let name = |field: &str| meta[field].as_str().expect("a name").to_owned();
        let key = (name("_index"), name("_id"));
        let newer = data
            .documents
            .get(&key)
            .is_some_and(|(stored, _)| *stored > version);
        let error = |status: u16, kind: &str| json!({"_id": key.1, "status": status, "error": {"type": kind, "reason": "refused"}});
        let result = if newer {
            error(409, "version_conflict_engine_exception")
        } else if source.as_ref().is_some_and(|source| source["bad"] == true) {
            error(400, "mapper_parsing_exception")
        } else {
            data.documents.insert(key.clone(), (version, source));
            json!({"_id": key.1, "status": 200})
        };
        items.push(json!({kind.as_str(): result}));
    }
    if std::mem::take(&mut data.loses_answer) {
        return (StatusCode::BAD_GATEWAY, String::new());
    }
    (StatusCode::OK, json!({"items": items}).to_string())
}
