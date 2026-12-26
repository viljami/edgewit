//! An experiment that runs: it searches for every query with the permissions of the user who wrote it.

use std::collections::HashMap;

use axum::http::Method;
use edgewit_core::id;
use edgewit_relevance::{
    judgments::{self, Ratings},
    likeness, metrics,
    queries::Entry,
    signature::Signature,
    variants::{self, Variant},
};
use futures_util::{StreamExt as _, stream};
use serde_json::{Value, json};

use super::{
    store::{Access, Kind, timestamp},
    template::fill,
};
use crate::{internal::Failed, sm_jobs::encode};

/// How many searches of an experiment run at the same time.
const AT_ONCE: usize = 4;

/// What an experiment does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Type {
    /// Compares the hits of two search configurations.
    Pairwise,
    /// Measures the hits of one by judgments.
    Pointwise,
    /// Tries ways to combine the queries of a hybrid search.
    Hybrid,
}

impl Type {
    pub fn named(name: &str) -> Option<Self> {
        let all = [Self::Pairwise, Self::Pointwise, Self::Hybrid];
        all.into_iter().find(|kind| kind.name() == name)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Pairwise => "PAIRWISE_COMPARISON",
            Self::Pointwise => "POINTWISE_EVALUATION",
            Self::Hybrid => "HYBRID_OPTIMIZER",
        }
    }
}

/// An experiment and the documents that it names.
pub(super) struct Run {
    pub id: String,
    pub kind: Type,
    pub size: u64,
    pub set: Value,
    pub configurations: Vec<Value>,
    pub judgments: Vec<Value>,
    pub access: Access,
    /// The id of this run, when a schedule began it.
    pub scheduled: Option<String>,
}

/// What a search found.
struct Found {
    ids: Vec<String>,
    took: Value,
}

/// One search that is measured by judgments, before and after.
struct Measured {
    variant: Value,
    result: Option<Value>,
}

/// The text of a field.
pub(super) fn field<'a>(document: &'a Value, name: &str) -> &'a str {
    document[name].as_str().unwrap_or_default()
}

impl Run {
    /// The run `scheduled` of an `experiment` that ran before, with what it names as that is now.
    ///
    /// # Errors
    ///
    /// Something that it names is not there any more.
    pub async fn again(
        access: Access,
        experiment: &Value,
        scheduled: String,
    ) -> Result<Self, String> {
        let list = |name: &str| {
            let ids = experiment[name].as_array().into_iter().flatten();
            ids.filter_map(Value::as_str).collect::<Vec<_>>()
        };
        let set = read(&access, Kind::Queries, &[field(experiment, "querySetId")]).await?;
        let configurations = list("searchConfigurationList");
        let configurations = read(&access, Kind::Configurations, &configurations).await?;
        let judgments = read(&access, Kind::Judgments, &list("judgmentList")).await?;
        Ok(Self {
            id: field(experiment, "id").to_owned(),
            kind: Type::named(field(experiment, "type")).ok_or("Invalid experiment type")?,
            size: experiment["size"].as_u64().unwrap_or_default(),
            set: set.into_iter().next().unwrap_or_default(),
            configurations,
            judgments,
            access,
            scheduled: Some(scheduled),
        })
    }

    /// Does it all and keeps what comes of it.
    pub async fn run(self) {
        let mut done = match self.results().await {
            Ok(results) => json!({"status": "COMPLETED", "results": results}),
            Err(why) => json!({"status": "ERROR", "results": [{"error": why}]}),
        };
        let signature = Signature::of(&self.set, &self.configurations, &self.judgments);
        done["inputSignature"] = signature.shown();
        if let Err(failed) = self.keep(&done).await {
            tracing::warn!(
                "cannot keep the results of the experiment [{}]: {}",
                self.id,
                failed.reason
            );
        }
    }

    async fn keep(&self, done: &Value) -> Result<(), Failed> {
        self.access.refresh().await?;
        let changed = self.access.change(Kind::Experiments, &self.id, done);
        match changed.await {
            // It was deleted while it ran.
            Err(failed) if failed.status == 404 => self.access.clear(&self.id).await,
            changed => changed,
        }
    }

    /// The results, as the document of the experiment has them.
    ///
    /// # Errors
    ///
    /// Why there are none.
    pub async fn results(&self) -> Result<Vec<Value>, String> {
        let ratings = judgments::by_query(&self.judgments)?;
        let mut results = Vec::new();
        for entry in Entry::all(&self.set) {
            let of_entry = match self.kind {
                Type::Pairwise => vec![self.compared(&entry).await?],
                Type::Pointwise => self.measured(&entry, &ratings, &[None]).await?,
                Type::Hybrid => {
                    let variants: Vec<_> = variants::all().into_iter().map(Some).collect();
                    let evaluated = self.measured(&entry, &ratings, &variants).await?;
                    vec![json!({
                        "searchConfigurationId": self.configurations[0]["id"], "queryText": entry.text,
                        "evaluationResults": evaluated,
                    })]
                }
            };
            results.extend(of_entry);
        }
        Ok(results)
    }

    /// The hits of both search configurations, and how alike they are.
    async fn compared(&self, entry: &Entry) -> Result<Value, String> {
        let mut lists = Vec::new();
        let mut snapshots = Vec::new();
        for configuration in &self.configurations {
            let mut found = self.search(configuration, entry, None).await?;
            // A search over many indices can find an id twice.
            let mut seen = std::collections::HashSet::new();
            found.ids.retain(|id| seen.insert(id.clone()));
            snapshots.push(json!({
                "searchConfigurationId": configuration["id"], "docIds": found.ids, "took": found.took,
            }));
            lists.push(found.ids);
        }
        Ok(json!({
            "query_text": entry.text, "snapshots": snapshots, "metrics": likeness::of(&lists[0], &lists[1]),
        }))
    }

    /// Searches once for each of `variants`, `None` for the search as it is, and measures the hits.
    async fn measured(
        &self,
        entry: &Entry,
        ratings: &HashMap<String, Ratings>,
        variants: &[Option<Variant>],
    ) -> Result<Vec<Value>, String> {
        let none = Ratings::new();
        let ratings = ratings.get(&entry.text).unwrap_or(&none);
        let searches: Vec<_> = variants
            .iter()
            .map(|variant| self.evaluated(entry, ratings, variant.as_ref()))
            .collect();
        let measured: Vec<Result<Measured, String>> =
            stream::iter(searches).buffered(AT_ONCE).collect().await;
        let (mut results, mut tried, mut shown) = (Vec::new(), Vec::new(), Vec::new());
        for measured in measured {
            let Measured { variant, result } = measured?;
            let evaluation = result.as_ref().map(|result| &result["id"]);
            shown.push(if self.kind == Type::Hybrid {
                json!({"evaluationId": evaluation, "experimentVariantId": variant["id"]})
            } else {
                json!({
                    "evaluationId": evaluation, "searchConfigurationId": self.configurations[0]["id"],
                    "queryText": entry.text,
                })
            });
            results.extend(result);
            tried.push(variant);
        }
        for (kind, documents) in [(Kind::Results, results), (Kind::Variants, tried)] {
            let written = self.access.put_all(kind, &documents).await;
            written.map_err(|failed| failed.reason)?;
        }
        Ok(shown)
    }

    /// One search and its numbers. That it fails is a result, too.
    async fn evaluated(
        &self,
        entry: &Entry,
        ratings: &Ratings,
        variant: Option<&Variant>,
    ) -> Result<Measured, String> {
        let configuration = &self.configurations[0];
        let new = || id::uuid().map_err(|err| err.to_string());
        let (id, evaluation) = (new()?, new()?);
        let parameters = variant.map_or_else(
            || {
                json!({
                    "searchConfigId": configuration["id"], "searchPipeline": field(configuration, "searchPipeline"),
                })
            },
            Variant::parameters,
        );
        let found = self.search(configuration, entry, variant).await;
        let mut results = json!({"evaluationResultId": evaluation});
        let mut result = None;
        match &found {
            Err(why) => results["error"] = json!(why),
            Ok(found) if found.ids.is_empty() => {
                results["details"] = json!("no search hits found");
                results["took"] = found.took.clone();
            }
            Ok(found) => {
                let size = usize::try_from(self.size).unwrap_or(usize::MAX);
                let judgments: Vec<&Value> = self
                    .judgments
                    .iter()
                    .map(|judgment| &judgment["id"])
                    .collect();
                let mut measured = json!({
                    "id": evaluation, "timestamp": timestamp(), "searchConfigurationId": configuration["id"],
                    "searchText": entry.text, "judgmentIds": judgments, "documentIds": found.ids,
                    "metrics": metrics::of(&found.ids, ratings, size), "experimentId": self.id,
                    "experimentVariantId": id, "took": found.took,
                });
                if let Some(run) = &self.scheduled {
                    measured["scheduledRunId"] = json!(run);
                }
                if let Some(variant) = variant {
                    measured["experimentVariantParameters"] = json!(variant.text());
                }
                result = Some(measured);
            }
        }
        let status = if found.is_ok() { "COMPLETED" } else { "ERROR" };
        let variant = json!({
            "id": id, "timestamp": timestamp(), "type": self.kind.name(), "status": status, "experimentId": self.id,
            "parameters": parameters, "results": results,
        });
        Ok(Measured { variant, result })
    }

    /// Searches for `entry` as `configuration` says it, or with the pipeline of `variant`.
    async fn search(
        &self,
        configuration: &Value,
        entry: &Entry,
        variant: Option<&Variant>,
    ) -> Result<Found, String> {
        let asked = Asked {
            access: &self.access,
            configuration,
            entry,
            size: self.size,
        };
        let answer = asked.send(variant).await?;
        let hits = answer["hits"]["hits"].as_array().into_iter().flatten();
        Ok(Found {
            ids: hits
                .filter_map(|hit| hit["_id"].as_str().map(str::to_owned))
                .collect(),
            took: answer["took"].clone(),
        })
    }
}

/// The documents `ids`.
async fn read(access: &Access, kind: Kind, ids: &[&str]) -> Result<Vec<Value>, String> {
    let mut documents = Vec::new();
    for id in ids {
        let found = access.get(kind, id).await.map_err(|failed| failed.reason)?;
        documents.push(found.ok_or_else(|| format!("{} [{id}] does not exist", kind.called()))?);
    }
    Ok(documents)
}

/// A search for `entry` as `configuration` says it, with the permissions of the user.
pub(super) struct Asked<'a> {
    pub access: &'a Access,
    pub configuration: &'a Value,
    pub entry: &'a Entry,
    pub size: u64,
}

impl Asked<'_> {
    /// The answer, with the pipeline of `variant` in place of that of the configuration.
    ///
    /// # Errors
    ///
    /// Why there is none.
    pub async fn send(&self, variant: Option<&Variant>) -> Result<Value, String> {
        let mut body = fill(field(self.configuration, "query"), self.entry, self.size)?;
        let index = encode(field(self.configuration, "index"));
        let mut path = format!("/{index}/_search");
        if let Some(variant) = variant {
            variants::check(&body)?;
            body["search_pipeline"] = variant.pipeline();
        } else {
            let pipeline = field(self.configuration, "searchPipeline");
            if !pipeline.is_empty() {
                path = format!("{path}?search_pipeline={}", encode(pipeline));
            }
        }
        let answer = self.access.ask(Method::POST, &path, &body).await;
        answer.map_err(|failed| failed.reason)
    }
}
