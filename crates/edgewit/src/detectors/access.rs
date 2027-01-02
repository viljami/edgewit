//! What a detector asks of the cluster: documents as the user who wrote it, and what it writes itself.

use std::{fmt::Write as _, sync::Arc, time::Duration};

use axum::{Router, http::Method};
use edgewit_core::{date_render, engine::Engine, search::now};
use edgewit_detector::{
    definition::{Definition, Purpose},
    forecast, result,
};
use edgewit_security::user::User;
use serde_json::{Value, json};

use crate::{
    internal::{Failed, as_user, replicas, send, send_with},
    node::Node,
    sm_jobs::encode,
};

use super::Detectors;

/// How long to wait before a request that failed for a while is sent again.
const WAITS: [Duration; 3] = [
    Duration::from_secs(1),
    Duration::from_secs(3),
    Duration::from_secs(9),
];

const DAY: i64 = 24 * 60 * 60 * 1000;

/// For how many days an index takes results, and for how many it is kept after that.
const ROLLED_AFTER: i64 = 7;
const KEPT: i64 = 30;

/// How many bytes of documents one `_bulk` has at most, about.
const BULK: usize = 4 * 1024 * 1024;

#[derive(Clone)]
pub(crate) struct Access {
    pub purpose: Purpose,
    pub engine: Arc<Engine>,
    pub node: Arc<Node>,
    api: Router,
    /// Who wrote the detector, when security is on.
    user: Option<User>,
}

impl Access {
    /// For a detector of `user`.
    ///
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn of(engine: &Arc<Engine>, node: &Arc<Node>, user: Option<User>) -> Result<Self, Failed> {
        Self::to(Purpose::Detect, (engine, node), user)
    }

    /// For a detector or a forecaster of `user`.
    ///
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn to(
        purpose: Purpose,
        (engine, node): (&Arc<Engine>, &Arc<Node>),
        user: Option<User>,
    ) -> Result<Self, Failed> {
        Ok(Self {
            purpose,
            engine: Arc::clone(engine),
            node: Arc::clone(node),
            api: node.api.get()?,
            user,
        })
    }

    /// What the node keeps for those of this purpose.
    pub fn detectors(&self) -> &Arc<Detectors> {
        Detectors::of(&self.node, self.purpose)
    }

    /// Searches the documents that `detector` watches, as its user.
    pub async fn search(&self, detector: &Definition, body: &Value) -> Result<Value, Failed> {
        let index: Vec<String> = detector.indices.iter().map(|index| encode(index)).collect();
        let index = index.join(",");
        let path = format!("/{index}/_search?allow_partial_search_results=false");
        self.ask(Method::POST, &path, Some(body)).await
    }

    /// Sends a request as the user, again after a while when the cluster cannot answer it now.
    pub async fn ask(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        let mut waits = Waits::default();
        loop {
            let answer = self.ask_once(method.clone(), path, body).await;
            if !waits.wait(answer.as_ref().err()).await {
                return answer;
            }
        }
    }

    async fn ask_once(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        let (api, extensions) = as_user(
            &self.node,
            &self.api,
            self.user.as_ref(),
            self.purpose.noun(),
        )?;
        send_with(api, method, path, body, extensions).await
    }

    /// Sends a request of the detectors themselves, whose indices are no business of the user.
    pub async fn own(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Value, Failed> {
        send(self.api.clone(), method, path, body).await
    }

    /// Searches the results in the indices that all detectors share.
    pub async fn results(&self, body: &Value) -> Result<Value, Failed> {
        let path = format!(
            "/{}*/_search?expand_wildcards=open,hidden",
            self.purpose.results().0
        );
        self.own(Method::POST, &path, Some(body)).await
    }

    /// Searches the results of `detector`, as the user when they are in an index of its own.
    pub async fn results_of(&self, detector: &Definition, body: &Value) -> Result<Value, Failed> {
        let Some(index) = &detector.result_index else {
            return self.results(body).await;
        };
        let path = format!("/{}/_search", encode(index));
        self.ask(Method::POST, &path, Some(body)).await
    }

    /// Writes the `results` of `detector` with their ids.
    pub async fn write(
        &self,
        detector: &Definition,
        results: Vec<(String, Value)>,
    ) -> Result<(), Failed> {
        if results.is_empty() {
            return Ok(());
        }
        let index = self.results_index(detector).await?;
        let mut lines = String::new();
        for (id, document) in results {
            let action = json!({"index": {"_index": index, "_id": id}});
            let _ = writeln!(lines, "{action}\n{document}");
            if lines.len() > BULK {
                self.bulk(detector.result_index.is_some(), std::mem::take(&mut lines))
                    .await?;
            }
        }
        self.bulk(detector.result_index.is_some(), lines).await
    }

    /// Sends the `lines` of a `_bulk`, as the user or not, again after a while when a shard cannot take them now.
    async fn bulk(&self, as_user: bool, lines: String) -> Result<(), Failed> {
        if lines.is_empty() {
            return Ok(());
        }
        let body = json!(lines);
        let mut waits = Waits::default();
        loop {
            let done = self.bulk_once(as_user, &body).await;
            if !waits.wait(done.as_ref().err()).await {
                return done;
            }
        }
    }

    async fn bulk_once(&self, as_user: bool, body: &Value) -> Result<(), Failed> {
        let answer = if as_user {
            self.ask_once(Method::POST, "/_bulk", Some(body)).await?
        } else {
            self.own(Method::POST, "/_bulk", Some(body)).await?
        };
        let items = answer["items"].as_array().into_iter().flatten();
        let refused = items.map(|item| &item["index"]);
        let mut refused = refused
            .filter_map(|item| Some((item["status"].as_u64()?, item["error"]["reason"].as_str()?)));
        refused.next().map_or(Ok(()), |(status, reason)| {
            Err(Failed {
                status: u16::try_from(status).unwrap_or(500),
                reason: reason.to_owned(),
            })
        })
    }

    /// The index that results of `detector` go to now, which is made when the last one took them for long enough. Indices
    /// that are too old are deleted then.
    async fn results_index(&self, detector: &Definition) -> Result<String, Failed> {
        let own = detector.result_index.as_deref();
        let (shared, history) = self.purpose.results();
        let (alias, start) = match own {
            Some(alias) => (alias, format!("{alias}-history-")),
            None => (shared, history.to_owned()),
        };
        let now = now();
        let days = |name: &str, usual: i64| detector.days(name).unwrap_or(usual) * DAY;
        let rolled_after = days("result_index_min_age", ROLLED_AFTER);
        let kept = rolled_after + days("result_index_ttl", KEPT);
        let mut indices = Vec::new();
        {
            let catalog = self.engine.catalog();
            for name in catalog.resolve(&format!("{start}*")).unwrap_or_default() {
                if let Some(meta) = catalog.get(&name) {
                    indices.push((now - meta.creation_date.cast_signed(), name));
                }
            }
        }
        indices.sort();
        if let Some((age, name)) = indices.first()
            && *age < rolled_after
        {
            return Ok(name.clone());
        }
        let day = date_render::render("yyyy.MM.dd", now);
        let name = format!("{start}{day}-{}", indices.len() + 1);
        let (is_hidden, mappings) = match self.purpose {
            Purpose::Detect => (true, result::mappings()),
            Purpose::Forecast => (false, forecast::mappings()),
        };
        let body = json!({
            "settings": {
                "index.hidden": is_hidden, "number_of_shards": 1, "number_of_replicas": replicas(self.api.clone()).await
            },
            "mappings": mappings,
            "aliases": {alias: {}},
        });
        self.create(own.is_some(), &name, &body).await?;
        for (_, old) in indices.iter().filter(|(age, _)| *age > kept) {
            let path = format!("/{}", encode(old));
            let deleted = match own {
                Some(_) => self.ask(Method::DELETE, &path, None).await,
                None => self.own(Method::DELETE, &path, None).await,
            };
            if let Err(failed) = deleted {
                tracing::warn!("cannot delete the old results [{old}]: {}", failed.reason);
            }
        }
        Ok(name)
    }

    async fn create(&self, as_user: bool, name: &str, body: &Value) -> Result<(), Failed> {
        let path = format!("/{}", encode(name));
        let created = if as_user {
            self.ask(Method::PUT, &path, Some(body)).await
        } else {
            self.own(Method::PUT, &path, Some(body)).await
        };
        match created {
            // Somebody else was faster.
            Err(failed) if !failed.reason.contains("already exists") => Err(failed),
            _ => Ok(()),
        }
    }

    /// Keeps the `models` of detectors, as documents with their ids.
    pub async fn keep(&self, models: Vec<(String, Value)>) -> Result<(), Failed> {
        if models.is_empty() {
            return Ok(());
        }
        let index = self.purpose.models();
        if self.engine.catalog().get(index).is_none() {
            let body = json!({
                "settings": {
                    "index.hidden": true, "number_of_shards": 1, "number_of_replicas": replicas(self.api.clone()).await
                },
                "mappings": {"dynamic": false, "properties": {"detector_id": {"type": "keyword"}}},
            });
            self.create(false, index, &body).await?;
        }
        for (id, model) in models {
            let action = json!({"index": {"_index": index, "_id": id}});
            self.bulk(false, format!("{action}\n{model}\n")).await?;
        }
        Ok(())
    }

    /// What [`Access::keep`] kept under `id`.
    pub async fn kept(&self, id: &str) -> Result<Option<Value>, Failed> {
        let index = self.purpose.models();
        if self.engine.catalog().get(index).is_none() {
            return Ok(None);
        }
        let path = format!("/{index}/_doc/{}", encode(id));
        let mut waits = Waits::default();
        loop {
            let found = self.own(Method::GET, &path, None).await;
            if waits.wait(found.as_ref().err()).await {
                continue;
            }
            return match found {
                Ok(mut found) => Ok(Some(found["_source"].take())),
                Err(failed) if failed.status == 404 => Ok(None),
                Err(failed) => Err(failed),
            };
        }
    }

    /// Forgets the models of the detector `id`.
    pub async fn forget(&self, id: &str) {
        let index = self.purpose.models();
        if self.engine.catalog().get(index).is_none() {
            return;
        }
        let path = format!("/{index}/_delete_by_query?conflicts=proceed&refresh=true");
        let body = json!({"query": {"term": {"detector_id": id}}});
        if let Err(failed) = self.own(Method::POST, &path, Some(&body)).await {
            tracing::warn!(
                "cannot delete the models of the detector [{id}]: {}",
                failed.reason
            );
        }
    }
}

/// The waits before a request that failed for a while is sent again.
#[derive(Default)]
struct Waits(usize);

impl Waits {
    /// Waits when the request that `failed` is worth another try. Whether it is.
    async fn wait(&mut self, failed: Option<&Failed>) -> bool {
        let is_brief = failed.is_some_and(|failed| matches!(failed.status, 429 | 503));
        let Some(wait) = WAITS.get(self.0).filter(|_| is_brief) else {
            return false;
        };
        self.0 += 1;
        tokio::time::sleep(*wait).await;
        true
    }
}
