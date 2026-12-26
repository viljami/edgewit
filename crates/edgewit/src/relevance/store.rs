//! The indices of the workbench, one for each kind of thing. They have OpenSearch's names and mappings, because its
//! dashboards read some of them on their own.

use std::{fmt::Write as _, sync::Arc};

use axum::{
    Router,
    http::{Method, StatusCode},
    response::Response,
};
use edgewit_core::{date_render, engine::Engine, search::now};
use edgewit_security::user::User;
use serde_json::{Value, json};

use super::refused;
use crate::{
    error::OpenSearchError,
    internal::{self, Failed, as_user, send, send_with},
    node::Node,
    sm_jobs::encode,
};

/// What there is an index of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Queries,
    Configurations,
    Judgments,
    Experiments,
    /// How good the hits of one query were.
    Results,
    /// What was tried with one query.
    Variants,
    /// When experiments run again.
    Jobs,
    /// What came of it.
    Runs,
}

impl Kind {
    pub fn index(self) -> &'static str {
        match self {
            Self::Queries => "search-relevance-queryset",
            Self::Configurations => "search-relevance-search-config",
            Self::Judgments => "search-relevance-judgment",
            Self::Experiments => ".plugins-search-relevance-experiment",
            Self::Results => "search-relevance-evaluation-result",
            Self::Variants => "search-relevance-experiment-variant",
            Self::Jobs => ".search-relevance-scheduled-experiment-jobs",
            Self::Runs => ".search-relevance-scheduled-experiment-history",
        }
    }

    /// The kind that `segment` of a path names.
    pub fn named(segment: &str) -> Option<Self> {
        match segment {
            "query_sets" => Some(Self::Queries),
            "search_configurations" => Some(Self::Configurations),
            "judgments" => Some(Self::Judgments),
            "experiments" => Some(Self::Experiments),
            _ => None,
        }
    }

    /// What errors call one of them, when something else names it.
    pub fn called(self) -> &'static str {
        match self {
            Self::Queries => "QuerySet",
            Self::Configurations => "SearchConfiguration",
            _ => "Judgment",
        }
    }

    /// The fields besides `id` and `timestamp`.
    fn fields(self) -> Value {
        let word = json!({"type": "keyword"});
        let text = json!({"type": "text"});
        let kept = json!({"type": "object", "dynamic": false});
        match self {
            Self::Queries => json!({
                "name": word, "description": text, "sampling": word,
                "querySetQueries": {"type": "nested", "properties": {
                    "queryText": text, "customFields": {"type": "object", "dynamic": true},
                }},
            }),
            Self::Configurations => json!({
                "name": word, "index": word, "queryBody": text, "searchPipeline": word, "description": text,
            }),
            Self::Judgments => json!({
                "name": word, "type": word, "metadata": kept,
                "judgmentRatings": {"type": "nested", "properties": {
                    "query": text,
                    "ratings": {"type": "nested", "properties": {"docId": text, "rating": {"type": "float"}}},
                }},
            }),
            Self::Experiments => {
                let hash = json!({"type": "keyword", "ignore_above": 128});
                json!({
                    "name": {"type": "text", "fields": {"keyword": word}}, "description": text,
                    "type": word, "status": word, "querySetId": word, "searchConfigurationList": word,
                    "judgmentList": word, "size": word, "isScheduled": word, "scheduledExperimentJobId": word,
                    "results": kept,
                    "inputSignature": {"type": "object", "dynamic": false, "properties": {
                        "query_set": hash, "judgment_list": hash, "search_configurations": hash,
                    }},
                })
            }
            Self::Results => json!({
                "searchConfigurationId": word, "experimentId": word, "experimentVariantId": word,
                "experimentVariantParameters": word, "scheduledRunId": word, "searchText": word,
                "judgmentList": word, "documentIds": word, "took": {"type": "long"},
                "metrics": {"type": "nested", "properties": {"metric": word, "value": {"type": "float"}}},
            }),
            Self::Variants => json!({
                "type": word, "status": word, "experimentId": word, "parameters": kept,
                "results": {"type": "nested", "properties": {"evaluationResultId": word}},
            }),
            Self::Jobs => json!({
                "enabled": {"type": "boolean"}, "enabledTime": {"type": "long"},
                "lastUpdateTime": {"type": "long"},
                "schedule": {"properties": {"cron": {"properties": {"expression": word, "timezone": word}}}},
            }),
            Self::Runs => json!({"experimentId": word, "status": word, "results": kept}),
        }
    }
}

/// What an experiment writes besides its own document.
const RESULTS: [Kind; 3] = [Kind::Results, Kind::Variants, Kind::Runs];

/// Whether there is an index `name`, which is no pattern and no alias, with all these `fields`.
pub(super) fn has_fields(engine: &Engine, name: &str, fields: &[&str]) -> bool {
    engine.catalog().get(name).is_some_and(|index| {
        let mappings = index.mappings.render();
        fields.iter().all(|field| {
            let path = field.replace('.', "/properties/");
            mappings.pointer(&format!("/properties/{path}")).is_some()
        })
    })
}

/// The time now, as the documents have it.
pub(super) fn timestamp() -> String {
    date_render::render("strict_date_time", now())
}

/// Which version of a document it is.
#[derive(Debug, Clone, Copy)]
pub(super) struct Version {
    seq_no: u64,
    term: u64,
}

impl Version {
    /// That of an answer about one document.
    fn of(answer: &Value) -> Self {
        let number = |name: &str| answer[name].as_u64().unwrap_or_default();
        Self {
            seq_no: number("_seq_no"),
            term: number("_primary_term"),
        }
    }
}

/// The cluster, as the workbench and as the user who uses it.
#[derive(Clone)]
pub(super) struct Access {
    pub engine: Arc<Engine>,
    pub node: Arc<Node>,
    api: Router,
    /// Who asks, when security is on.
    user: Option<User>,
}

impl Access {
    /// For a request of `user`.
    ///
    /// # Errors
    ///
    /// The node starts or stops just now.
    pub fn of(engine: &Arc<Engine>, node: &Arc<Node>, user: Option<User>) -> Result<Self, Failed> {
        Ok(Self {
            engine: Arc::clone(engine),
            node: Arc::clone(node),
            api: node.api.get()?,
            user,
        })
    }

    /// Sends a request with the permissions of the user.
    pub async fn ask(&self, method: Method, path: &str, body: &Value) -> Result<Value, Failed> {
        let (api, extensions) = as_user(&self.node, &self.api, self.user.as_ref(), "request")?;
        send_with(api, method, path, Some(body), extensions).await
    }

    async fn own(&self, method: Method, path: &str, body: Option<&Value>) -> Result<Value, Failed> {
        send(self.api.clone(), method, path, body).await
    }

    /// Makes the index of `kind`, unless it is there.
    async fn prepare(&self, kind: Kind) -> Result<(), Failed> {
        if self.has(kind) {
            return Ok(());
        }
        let mut fields = kind.fields();
        fields["id"] = json!({"type": "keyword"});
        fields["timestamp"] = json!({"type": "date", "format": "strict_date_time"});
        let settings = json!({"index.hidden": kind.index().starts_with('.')});
        let mappings = json!({"properties": fields});
        internal::create_index(&self.api, kind.index(), settings, &mappings).await
    }

    /// Keeps `document`, whose `id` is its id, in place of the one before it.
    pub async fn put(&self, kind: Kind, document: &Value) -> Result<(), Failed> {
        self.prepare(kind).await?;
        let id = encode(document["id"].as_str().unwrap_or_default());
        let path = format!("/{}/_doc/{id}?refresh=true", kind.index());
        self.own(Method::PUT, &path, Some(document))
            .await
            .map(|_| ())
    }

    /// [`Access::put`] for many of one kind, of which searches may learn a little later.
    pub async fn put_all(&self, kind: Kind, documents: &[Value]) -> Result<(), Failed> {
        if documents.is_empty() {
            return Ok(());
        }
        self.prepare(kind).await?;
        let mut lines = String::new();
        for document in documents {
            let action = json!({"index": {"_id": document["id"]}});
            let _ = writeln!(lines, "{action}\n{document}");
        }
        let path = format!("/{}/_bulk", kind.index());
        let answer = self.own(Method::POST, &path, Some(&json!(lines))).await?;
        let items = answer["items"].as_array().into_iter().flatten();
        let mut refused = items.filter_map(|item| item["index"]["error"]["reason"].as_str());
        refused.next().map_or(Ok(()), |reason| {
            Err(Failed::without_answer(reason.to_owned()))
        })
    }

    /// Puts `document` in place of its `version`: the new version.
    ///
    /// # Errors
    ///
    /// A 409 when there is another version by now, or none.
    pub async fn replace(
        &self,
        kind: Kind,
        document: &Value,
        version: Version,
    ) -> Result<Version, Failed> {
        let id = encode(document["id"].as_str().unwrap_or_default());
        let Version { seq_no, term } = version;
        let path = format!(
            "/{}/_doc/{id}?refresh=true&if_seq_no={seq_no}&if_primary_term={term}",
            kind.index()
        );
        let written = self.own(Method::PUT, &path, Some(document)).await?;
        Ok(Version::of(&written))
    }

    /// Changes the fields in `part` of the document `id`.
    pub async fn change(&self, kind: Kind, id: &str, part: &Value) -> Result<(), Failed> {
        let path = format!("/{}/_update/{}?refresh=true", kind.index(), encode(id));
        let body = json!({"doc": part});
        self.own(Method::POST, &path, Some(&body)).await.map(|_| ())
    }

    /// The document `id`, if it is there.
    pub async fn get(&self, kind: Kind, id: &str) -> Result<Option<Value>, Failed> {
        let found = self.versioned(kind, id).await?;
        Ok(found.map(|(document, _)| document))
    }

    /// The document `id`, if it is there, and its version.
    pub async fn versioned(
        &self,
        kind: Kind,
        id: &str,
    ) -> Result<Option<(Value, Version)>, Failed> {
        if !self.has(kind) {
            return Ok(None);
        }
        let path = format!("/{}/_doc/{}", kind.index(), encode(id));
        match self.own(Method::GET, &path, None).await {
            Ok(mut found) => {
                let version = Version::of(&found);
                Ok(Some((found["_source"].take(), version)))
            }
            Err(failed) if failed.status == 404 => Ok(None),
            Err(failed) => Err(failed),
        }
    }

    /// Searches the documents of `kind`: the status and the answer. There are none while nobody wrote one.
    pub async fn search(&self, kind: Kind, body: &Value) -> Result<(StatusCode, Value), Failed> {
        let path = format!("/{}/_search?ignore_unavailable=true", kind.index());
        internal::answer(self.api.clone(), Method::POST, &path, Some(body)).await
    }

    /// Deletes the document `id`: the status and the answer.
    pub async fn delete(&self, kind: Kind, id: &str) -> Result<(StatusCode, Value), Failed> {
        self.prepare(kind).await?;
        let path = format!("/{}/_doc/{}?refresh=true", kind.index(), encode(id));
        internal::answer(self.api.clone(), Method::DELETE, &path, None).await
    }

    /// Deletes what the experiment `id` left behind.
    pub async fn clear(&self, id: &str) -> Result<(), Failed> {
        self.refresh().await?;
        for kind in RESULTS.into_iter().filter(|kind| self.has(*kind)) {
            let path = format!(
                "/{}/_delete_by_query?conflicts=proceed&refresh=true",
                kind.index()
            );
            let body = json!({"query": {"term": {"experimentId": id}}});
            self.own(Method::POST, &path, Some(&body)).await?;
        }
        Ok(())
    }

    /// Has the experiment `id` not run again, through the API: another node may keep the schedules.
    pub async fn unschedule(&self, id: &str) -> Result<(), Failed> {
        let path = format!("{}/experiments/schedule/{}", super::PATH, encode(id));
        self.own(Method::DELETE, &path, None).await.map(|_| ())
    }

    /// Lets searches find all results of the experiments.
    pub async fn refresh(&self) -> Result<(), Failed> {
        for kind in RESULTS.into_iter().filter(|kind| self.has(*kind)) {
            let path = format!("/{}/_refresh", kind.index());
            self.own(Method::POST, &path, None).await?;
        }
        Ok(())
    }

    fn has(&self, kind: Kind) -> bool {
        self.engine.catalog().get(kind.index()).is_some()
    }

    /// The document `id`, which something else names.
    ///
    /// # Errors
    ///
    /// 400 when it is not there.
    pub async fn referred(&self, kind: Kind, id: &str) -> Result<Value, Response> {
        let what = kind.called();
        if id.trim().is_empty() {
            return Err(refused(400, format!("{what} ID cannot be null or empty")));
        }
        let found = self.get(kind, id).await.map_err(OpenSearchError::from)?;
        found.ok_or_else(|| refused(400, format!("{what} [{id}] does not exist")))
    }

    /// The ids of up to three experiments whose `field` names `id`.
    pub async fn used_by(&self, field: &str, id: &str) -> Result<Vec<String>, Failed> {
        let body = json!({"query": {"term": {field: id}}, "size": 3, "_source": false});
        let (_, found) = self.search(Kind::Experiments, &body).await?;
        let hits = found["hits"]["hits"].as_array().into_iter().flatten();
        Ok(hits
            .filter_map(|hit| hit["_id"].as_str().map(str::to_owned))
            .collect())
    }
}
