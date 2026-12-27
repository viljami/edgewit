//! Judgments that a language model makes: it reads the hits of the search configurations for every query of a query set,
//! and rates them.

use std::collections::{BTreeMap, HashMap, HashSet};

use axum::{http::Method, response::Response};
use edgewit_core::engine::Engine;
use edgewit_relevance::{
    answer,
    prompt::{self, Hit, Prompt, Scale},
    queries::Entry,
    rated,
};
use futures_util::{StreamExt as _, stream};
use serde_json::{Map, Value, json};

use super::{
    Given, refused,
    run::{Asked, field},
    store::{Access, Kind},
    wrong,
};
use crate::{error::OpenSearchError, sm_jobs::encode};

/// How many queries are rated at the same time.
const AT_ONCE: usize = 4;

/// How many judgments one can take ratings from.
const MOST_EXISTING: usize = 5;

/// The fields that a model cannot read.
const VECTORS: [&str; 3] = ["knn_vector", "rank_features", "sparse_vector"];

/// What a judgment by a model needs, as its document has it in `metadata`.
pub(super) async fn asked(access: &Access, given: &Given) -> Result<Value, Response> {
    let model = given.text("modelId")?;
    let model = model.ok_or_else(|| refused(400, "modelId is required for LLM_JUDGMENT"))?;
    let size = given
        .number("size")?
        .and_then(|size| u64::try_from(size).ok());
    let size = size.ok_or_else(|| wrong("size is required"))?;
    let limit = prompt::limit(given.value("tokenLimit")).map_err(wrong)?;
    let template = prompt::template(given.text("promptTemplate")?);
    let template = template.map_err(|why| refused(400, why))?;
    let named = given.text("llmJudgmentRatingType")?;
    let scale = named.map(|name| {
        Scale::named(name).ok_or_else(|| {
            refused(
                400,
                format!(
                    "Invalid RatingType: '{name}'. Valid values are: {}, {}",
                    Scale::Score.name(),
                    Scale::Binary.name()
                ),
            )
        })
    });
    let scale = scale.transpose()?;
    let configurations = given.list("searchConfigurationList");
    let set = given.text("querySetId")?.unwrap_or_default();
    let existing = given.list("existingJudgments");
    if existing.len() > MOST_EXISTING {
        return Err(refused(
            400,
            format!(
                "Too many existing judgments referenced: {}. Maximum allowed is {MOST_EXISTING}",
                existing.len()
            ),
        ));
    }
    access.referred(Kind::Queries, set).await?;
    if configurations.is_empty() {
        return Err(wrong("searchConfigurationList cannot be null or empty"));
    }
    let indices = indices(access, &configurations).await?;
    for id in &existing {
        fits(access, id, scale.unwrap_or_default(), &indices).await?;
    }
    let mut metadata = json!({
        "modelId": model, "querySetId": set, "size": size, "searchConfigurationList": configurations,
        "tokenLimit": limit, "contextFields": given.list("contextFields"),
        "ignoreFailure": given.value("ignoreFailure") == true, "promptTemplate": template,
        "llmJudgmentRatingType": scale.map(Scale::name),
    });
    if !existing.is_empty() {
        metadata["existingJudgments"] = json!(existing);
    }
    Ok(metadata)
}

/// The indices that search configurations search.
async fn indices(access: &Access, ids: &[String]) -> Result<HashSet<String>, Response> {
    let mut indices = HashSet::new();
    for id in ids {
        let found = access.referred(Kind::Configurations, id).await?;
        indices.insert(field(&found, "index").to_owned());
    }
    Ok(indices)
}

/// Checks that the ratings of the judgment `id` say the same as those of a new one of `scale`, about documents of the
/// same `indices`.
async fn fits(
    access: &Access,
    id: &str,
    scale: Scale,
    indices: &HashSet<String>,
) -> Result<(), Response> {
    let bad = |why: String| refused(400, format!("Existing judgment [{id}] {why}"));
    let found = access.get(Kind::Judgments, id).await;
    let found = found.map_err(OpenSearchError::from)?;
    let found = found.ok_or_else(|| bad("does not exist".into()))?;
    let metadata = &found["metadata"];
    let configurations = texts(&metadata["searchConfigurationList"]);
    if configurations.is_empty() {
        return Err(bad(
            "does not record its target index (no search configurations) and cannot be reused"
                .into(),
        ));
    }
    let its = scale_of(metadata).map_err(|name| {
        bad(format!(
            "records an unrecognized rating type [{name}] and cannot be reused"
        ))
    })?;
    if its != scale {
        return Err(bad(format!(
            "uses rating type {} and cannot be reused in a {} judgment; the rating scales are not comparable",
            its.name(),
            scale.name()
        )));
    }
    let its = self::indices(access, &configurations).await?;
    if indices.is_subset(&its) {
        return Ok(());
    }
    let list = |indices: &HashSet<String>| {
        let mut indices: Vec<&str> = indices.iter().map(String::as_str).collect();
        indices.sort_unstable();
        indices.join(", ")
    };
    Err(bad(format!(
        "was generated for a different target index and cannot be reused. Requested index(es): [{}], existing judgment index(es): [{}]",
        list(indices),
        list(&its)
    )))
}

fn texts(list: &Value) -> Vec<String> {
    let list = list.as_array().into_iter().flatten();
    list.filter_map(|text| text.as_str().map(str::to_owned))
        .collect()
}

/// How the judgment with `metadata` rates.
///
/// # Errors
///
/// The name of a scale that there is not.
pub(super) fn scale_of(metadata: &Value) -> Result<Scale, String> {
    match &metadata["llmJudgmentRatingType"] {
        Value::Null => Ok(Scale::default()),
        name => Scale::named(name.as_str().unwrap_or_default()).ok_or_else(|| name.to_string()),
    }
}

/// A judgment that a model makes.
pub(super) struct Rating {
    access: Access,
    metadata: Value,
    configurations: Vec<Value>,
    prompt: Prompt,
    /// The fields that the model does not see.
    hidden: HashSet<String>,
}

/// A document as a search found it.
struct Seen {
    id: String,
    source: Value,
}

impl Rating {
    /// For the judgment with `metadata`.
    ///
    /// # Errors
    ///
    /// What it needs is not there any more.
    pub async fn of(access: Access, metadata: Value) -> Result<Self, String> {
        let mut configurations = Vec::new();
        for id in texts(&metadata["searchConfigurationList"]) {
            let found = access.get(Kind::Configurations, &id).await;
            let found = found.map_err(|failed| failed.reason)?;
            configurations
                .push(found.ok_or_else(|| format!("SearchConfiguration [{id}] does not exist"))?);
        }
        let first = configurations
            .first()
            .ok_or("No valid search configurations found")?;
        let hidden = hidden(&access.engine, field(first, "index"));
        let template = metadata["promptTemplate"].as_str();
        let prompt = Prompt {
            scale: scale_of(&metadata)?,
            template: template.unwrap_or(prompt::TEMPLATE).to_owned(),
            limit: metadata["tokenLimit"].as_u64().unwrap_or(prompt::TOKENS),
        };
        Ok(Self {
            access,
            metadata,
            configurations,
            prompt,
            hidden,
        })
    }

    /// The index of the documents.
    pub fn index(&self) -> &str {
        field(&self.configurations[0], "index")
    }

    /// Rates the hits for every query of the query set.
    ///
    /// # Errors
    ///
    /// The query set or a judgment with ratings to take over is not there.
    pub async fn all(&self) -> Result<Vec<Value>, String> {
        let set = field(&self.metadata, "querySetId");
        let set = self.access.get(Kind::Queries, set).await;
        let set = set
            .map_err(|failed| failed.reason)?
            .ok_or("The query set is gone")?;
        let known = self.known().await?;
        let entries = Entry::all(&set);
        let rated: Vec<_> = entries
            .iter()
            .map(|entry| self.entry(entry, &known))
            .collect();
        Ok(stream::iter(rated).buffered(AT_ONCE).collect().await)
    }

    /// The ratings that judgments before this one have, by query and document. The first one counts.
    async fn known(&self) -> Result<HashMap<String, BTreeMap<String, f64>>, String> {
        let mut known: HashMap<String, BTreeMap<String, f64>> = HashMap::new();
        for id in texts(&self.metadata["existingJudgments"]) {
            let found = self.access.get(Kind::Judgments, &id).await;
            let found = found.map_err(|failed| failed.reason)?.unwrap_or_default();
            for judged in found["judgmentRatings"].as_array().into_iter().flatten() {
                let key = Entry::of_key(field(judged, "query")).key();
                let ratings = known.entry(key).or_default();
                for rating in judged["ratings"].as_array().into_iter().flatten() {
                    if let Ok(number) = field(rating, "rating").parse() {
                        let id = field(rating, "docId").to_owned();
                        ratings.entry(id).or_insert(number);
                    }
                }
            }
        }
        Ok(known)
    }

    /// Finds the hits for `entry` and rates those that are not `known`.
    async fn entry(&self, entry: &Entry, known: &HashMap<String, BTreeMap<String, f64>>) -> Value {
        let size = self.metadata["size"].as_u64().unwrap_or_default();
        let (mut seen, mut why): (Vec<Seen>, _) = (Vec::new(), None);
        for configuration in &self.configurations {
            let asked = Asked {
                access: &self.access,
                configuration,
                entry,
                size,
            };
            match asked.send(None).await {
                Err(failed) => why = why.or(Some(failed)),
                Ok(answer) => {
                    for hit in answer["hits"]["hits"].as_array().into_iter().flatten() {
                        let id = field(hit, "_id");
                        if seen.iter().all(|seen| seen.id != id) {
                            seen.push(Seen {
                                id: id.to_owned(),
                                source: hit["_source"].clone(),
                            });
                        }
                    }
                }
            }
        }
        let known = known.get(&entry.key()).cloned().unwrap_or_default();
        self.judged(entry, &seen, known, why).await
    }

    /// Rates the documents with these `ids` again, for the query `key`.
    ///
    /// # Errors
    ///
    /// They cannot be read, or not all are there.
    pub async fn again(&self, key: &str, ids: &[String]) -> Result<Value, String> {
        let path = format!("/{}/_mget", encode(self.index()));
        let found = self
            .access
            .ask(Method::POST, &path, &json!({"ids": ids}))
            .await;
        let found = found.map_err(|failed| failed.reason)?;
        let (mut seen, mut gone) = (Vec::new(), Vec::new());
        for document in found["docs"].as_array().into_iter().flatten() {
            let id = field(document, "_id").to_owned();
            if document["found"] == true {
                let source = document["_source"].clone();
                seen.push(Seen { id, source });
            } else {
                gone.push(id);
            }
        }
        if !gone.is_empty() {
            return Err(format!(
                "Cannot retry: document(s) no longer exist in index [{}]: [{}]",
                self.index(),
                gone.join(", ")
            ));
        }
        let entry = Entry::of_key(key);
        let mut judged = self.judged(&entry, &seen, BTreeMap::new(), None).await;
        judged["query"] = json!(key);
        Ok(judged)
    }

    /// Asks the model about the documents in `seen` without a rating in `ratings`. `why` is what went wrong before.
    async fn judged(
        &self,
        entry: &Entry,
        seen: &[Seen],
        mut ratings: BTreeMap<String, f64>,
        mut why: Option<String>,
    ) -> Value {
        let new = seen.iter().filter(|seen| !ratings.contains_key(&seen.id));
        let index = self.index();
        let new: Vec<Hit> = new
            .map(|seen| Hit {
                id: format!("{index}::{}", seen.id),
                source: self.shown(&seen.source).to_string(),
            })
            .collect();
        for call in self.prompt.calls(entry, &new) {
            match self.call(&call).await {
                Err(failed) => why = why.or(Some(failed)),
                Ok(rated) => {
                    for (id, rating) in rated {
                        // Some models leave the index out.
                        let bare = id.strip_prefix(index).and_then(|id| id.strip_prefix("::"));
                        ratings.insert(bare.unwrap_or(&id).to_owned(), rating);
                    }
                }
            }
        }
        let sent: Vec<String> = seen.iter().map(|seen| seen.id.clone()).collect();
        rated::query(&entry.key(), &sent, &ratings, why)
    }

    /// What the model answers to one call, with the permissions of the user.
    async fn call(&self, parameters: &Value) -> Result<BTreeMap<String, f64>, String> {
        let model = encode(field(&self.metadata, "modelId"));
        let path = format!("/_plugins/_ml/models/{model}/_predict");
        let body = json!({"parameters": parameters});
        let answer = self.access.ask(Method::POST, &path, &body).await;
        let answer = answer.map_err(|failed| failed.reason)?;
        let data = &answer["inference_results"][0]["output"][0]["dataAsMap"];
        answer::ratings(answer::said(data)?, self.prompt.scale)
    }

    /// What the model sees of a document.
    fn shown(&self, source: &Value) -> Value {
        let wanted = texts(&self.metadata["contextFields"]);
        if wanted.is_empty() {
            return without(source, &self.hidden);
        }
        let fields = source.as_object().into_iter().flatten();
        let fields = fields.filter(|(name, _)| wanted.contains(name));
        let fields: Map<String, Value> = fields
            .map(|(name, value)| (name.clone(), value.clone()))
            .collect();
        Value::Object(fields)
    }
}

/// `source` without the fields `hidden`, on any level.
fn without(source: &Value, hidden: &HashSet<String>) -> Value {
    match source {
        Value::Object(fields) => {
            let fields = fields.iter().filter(|(name, _)| !hidden.contains(*name));
            let fields = fields.map(|(name, value)| (name.clone(), without(value, hidden)));
            Value::Object(fields.collect())
        }
        Value::Array(values) => values.iter().map(|value| without(value, hidden)).collect(),
        value => value.clone(),
    }
}

/// The names of the fields of vectors in `index`.
fn hidden(engine: &Engine, index: &str) -> HashSet<String> {
    let mut hidden = HashSet::new();
    if let Some(index) = engine.catalog().get(index) {
        collect(&index.mappings.render(), &mut hidden);
    }
    hidden
}

fn collect(mapping: &Value, hidden: &mut HashSet<String>) {
    for (name, field) in mapping["properties"].as_object().into_iter().flatten() {
        if VECTORS.contains(&self::field(field, "type")) {
            hidden.insert(name.clone());
        }
        collect(field, hidden);
    }
}
