//! The index with the models, by the name that OpenSearch's plugin has for it.

use axum::{
    Router,
    http::{Method, StatusCode},
};
use edgewit_core::vector_models::MAPPINGS;
use serde_json::{Value, json};

use crate::{
    internal::{self, Failed, send},
    node::Node,
    sm_jobs::encode,
};

pub(super) const INDEX: &str = ".opensearch-knn-models";

/// The index, through the API of the whole cluster.
pub(super) struct Store(Router);

impl Store {
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn of(node: &Node) -> Result<Self, Failed> {
        node.api.get().map(Self)
    }

    /// The document of the model `id`.
    pub async fn get(&self, id: &str) -> Result<Option<Value>, Failed> {
        let path = format!("/{INDEX}/_doc/{}", encode(id));
        match send(self.0.clone(), Method::GET, &path, None).await {
            Ok(mut found) => Ok(Some(found["_source"].take())),
            Err(failed) if failed.status == 404 => Ok(None),
            Err(failed) => Err(failed),
        }
    }

    /// Writes the `document` of the new model `id`.
    pub async fn create(&self, id: &str, document: &Value) -> Result<(), Failed> {
        let mappings = serde_json::from_str(MAPPINGS).map_err(Failed::without_answer)?;
        internal::create_index(&self.0, INDEX, json!({"index.hidden": true}), &mappings).await?;
        let path = format!("/{INDEX}/_create/{}?refresh=true", encode(id));
        let written = send(self.0.clone(), Method::PUT, &path, Some(document));
        written.await.map(drop)
    }

    pub async fn delete(&self, id: &str) -> Result<(), Failed> {
        let path = format!("/{INDEX}/_doc/{}?refresh=true", encode(id));
        let gone = send(self.0.clone(), Method::DELETE, &path, None);
        gone.await.map(drop)
    }

    /// The answer to a search of the models with the parameters `query`.
    pub async fn search(&self, query: &str, body: String) -> Result<(StatusCode, Value), Failed> {
        let path = format!("/{INDEX}/_search?{query}");
        let body = (!body.is_empty()).then(|| Value::from(body));
        internal::answer(self.0.clone(), Method::POST, &path, body.as_ref()).await
    }
}
