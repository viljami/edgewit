//! The index of the objects, with OpenSearch's name and fields.

use std::{collections::BTreeMap, sync::Arc};

use axum::{Router, http::Method};
use edgewit_core::{engine::Engine, id};
use serde_json::{Value, json};

use super::shape::types;
use crate::{
    internal::{self, Failed, send},
    sm_jobs::encode,
    state::AppState,
};

const INDEX: &str = ".opensearch-observability";

/// One saved object.
#[derive(Debug, Clone)]
pub(super) struct Saved {
    pub id: String,
    pub document: Value,
}

impl Saved {
    /// The document that `hit` has, if it has one.
    fn of(mut hit: Value) -> Option<Self> {
        let id = hit["_id"].as_str()?.to_owned();
        let document = hit["_source"].take();
        document.is_object().then_some(Self { id, document })
    }

    pub fn tenant(&self) -> &str {
        self.document["tenant"].as_str().unwrap_or_default()
    }

    /// The names of those who can see it.
    pub fn access(&self) -> Vec<&str> {
        let names = self.document["access"].as_array().into_iter().flatten();
        names.filter_map(Value::as_str).collect()
    }

    pub fn created(&self) -> i64 {
        self.document["createdTimeMs"].as_i64().unwrap_or_default()
    }

    /// As an answer shows it; who can see it only when `access`.
    pub fn shown(self, access: bool) -> Value {
        let mut shown = self.document;
        shown["objectId"] = self.id.into();
        if !access && let Some(fields) = shown.as_object_mut() {
            fields.remove("access");
        }
        shown
    }
}

/// The index, through the API of the whole cluster.
pub(super) struct Objects {
    engine: Arc<Engine>,
    api: Router,
}

impl Objects {
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn of(state: &AppState) -> Result<Self, Failed> {
        Ok(Self {
            engine: Arc::clone(&state.engine),
            api: state.node.api.get()?,
        })
    }

    async fn ask(&self, method: Method, path: &str, body: &Value) -> Result<Value, Failed> {
        send(self.api.clone(), method, path, Some(body)).await
    }

    fn is_there(&self) -> bool {
        self.engine.catalog().get(INDEX).is_some()
    }

    /// Makes the index, unless it is there.
    async fn prepare(&self) -> Result<(), Failed> {
        if self.is_there() {
            return Ok(());
        }
        let time = json!({"type": "date", "format": "epoch_millis"});
        let word = json!({"type": "keyword"});
        let mut fields = json!({
            "lastUpdatedTimeMs": time, "createdTimeMs": time, "tenant": word, "access": word, "type": word,
        });
        for kind in types() {
            let name = json!({"type": "text", "fields": {"keyword": word}});
            fields[kind] = json!({"properties": {"name": name}});
        }
        let mappings = json!({"dynamic": "false", "properties": fields});
        internal::create_index(&self.api, INDEX, json!({"index.hidden": true}), &mappings).await
    }

    /// Writes `document` as a new object: its id.
    ///
    /// # Errors
    ///
    /// A 409 when `id` is taken.
    pub async fn create(&self, id: Option<&str>, document: &Value) -> Result<String, Failed> {
        let id = match id {
            Some("") => {
                return Err(Failed {
                    status: 400,
                    reason: "if _id is specified it must not be empty".to_owned(),
                });
            }
            Some(id) => id.to_owned(),
            None => id::generate().map_err(|err| Failed::without_answer(err.to_string()))?,
        };
        self.prepare().await?;
        let path = format!("/{INDEX}/_create/{}?refresh=true", encode(&id));
        self.ask(Method::PUT, &path, document).await?;
        Ok(id)
    }

    /// Changes the fields of the object `id` that `part` has.
    pub async fn change(&self, id: &str, part: &Value) -> Result<(), Failed> {
        let path = format!("/{INDEX}/_update/{}?refresh=true", encode(id));
        let body = json!({"doc": part});
        self.ask(Method::POST, &path, &body).await.map(|_| ())
    }

    /// The object `id`, if it is there.
    pub async fn get(&self, id: &str) -> Result<Option<Saved>, Failed> {
        if id.is_empty() {
            return Err(Failed {
                status: 400,
                reason: "Validation Failed: 1: id is missing;".to_owned(),
            });
        }
        let found = self.get_all(&[id.to_owned()]).await?;
        Ok(found.into_iter().next())
    }

    /// Those of the objects `ids` that are there.
    pub async fn get_all(&self, ids: &[String]) -> Result<Vec<Saved>, Failed> {
        if !self.is_there() {
            return Ok(Vec::new());
        }
        let path = format!("/{INDEX}/_mget");
        let mut found = self.ask(Method::POST, &path, &json!({"ids": ids})).await?;
        Ok(saved(found["docs"].take()))
    }

    /// Runs `search`: how many objects it finds, whether these are all, and those it shows.
    pub async fn search(&self, search: &Value) -> Result<(u64, String, Vec<Saved>), Failed> {
        let path = format!("/{INDEX}/_search?ignore_unavailable=true");
        let mut found = self.ask(Method::POST, &path, search).await?;
        let total = &found["hits"]["total"];
        let all = total["value"].as_u64().unwrap_or_default();
        let relation = total["relation"].as_str().unwrap_or("eq").to_owned();
        Ok((all, relation, saved(found["hits"]["hits"].take())))
    }

    /// Deletes the objects `ids`: `OK` for each, or what kept it.
    pub async fn delete(&self, ids: &[String]) -> Result<BTreeMap<String, String>, Failed> {
        let lines = ids
            .iter()
            .map(|id| format!("{}\n", json!({"delete": {"_id": id}})));
        let lines = json!(lines.collect::<Vec<_>>().concat());
        let path = format!("/{INDEX}/_bulk?refresh=true");
        let answer = self.ask(Method::POST, &path, &lines).await?;
        let items = answer["items"].as_array().into_iter().flatten();
        let deleted = items.filter_map(|item| {
            let item = &item["delete"];
            let status = u16::try_from(item["status"].as_u64()?).ok()?;
            Some((item["_id"].as_str()?.to_owned(), java_name(status)))
        });
        Ok(deleted.collect())
    }
}

/// The documents that `hits`, a list, have.
fn saved(hits: Value) -> Vec<Saved> {
    let Value::Array(hits) = hits else {
        return Vec::new();
    };
    hits.into_iter().filter_map(Saved::of).collect()
}

/// The name of `status` in Java, such as `NOT_FOUND`.
fn java_name(status: u16) -> String {
    let status = axum::http::StatusCode::from_u16(status).unwrap_or_default();
    let reason = status.canonical_reason().unwrap_or_default();
    reason.to_uppercase().replace(' ', "_")
}
