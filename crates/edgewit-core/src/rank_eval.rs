//! `_rank_eval` (ADR 0262): how well searches rank the documents that people have rated.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/rank-eval/>

mod build;
mod metric;
mod parse;
mod template;

use std::collections::{BTreeMap, HashMap};

use serde_json::{Map, Value, json};

use self::{metric::Metric, template::Source};
use crate::{
    aggs::state::Kahan,
    error::IndexError,
    json_tree::{Field, Kind, Node, Pos},
    mustache::{Limits, Template},
    scripts::Scripts,
    search::request::{self, first_value},
};

/// A request to measure how searches rank.
#[derive(Debug, Clone)]
pub struct RankEval {
    requests: Vec<Request>,
    metric: Metric,
    templates: BTreeMap<String, Source>,
    max_concurrent_searches: i32,
}

/// A search with the ratings of documents that it should or should not find.
#[derive(Debug, Clone)]
struct Request {
    id: String,
    ratings: Vec<Rated>,
    search: Search,
    /// The fields of `_source` that the answer shows.
    summary_fields: Vec<String>,
}

#[derive(Debug, Clone)]
enum Search {
    Body(Node),
    Template {
        id: String,
        params: Map<String, Value>,
    },
}

/// How relevant a document is to a search.
#[derive(Debug, Clone)]
struct Rated {
    /// The index and the id of the document.
    key: (String, String),
    rating: i32,
}

/// The searches to run, and what becomes of their answers.
#[derive(Debug, Clone)]
pub struct Evaluation {
    metric: Metric,
    /// The requests with the bodies of their searches.
    asked: Vec<(Request, String)>,
    /// The errors of the requests that made no search, by id.
    failures: Vec<(String, IndexError)>,
    pub max_concurrent_searches: i32,
}

impl RankEval {
    /// Reads a request's body.
    ///
    /// # Errors
    ///
    /// 400 for a body OpenSearch refuses.
    pub fn parse(body: &str) -> Result<Self, IndexError> {
        parse::parse(body)
    }

    /// The searches of the requests, those of templates written out.
    ///
    /// # Errors
    ///
    /// 400 for a template OpenSearch refuses, 404 for a stored script that there is not.
    pub fn evaluation(self, scripts: &Scripts) -> Result<Evaluation, IndexError> {
        let templates = self
            .templates
            .iter()
            .map(|(id, script)| Ok((id.as_str(), script.template(scripts)?)));
        let templates: HashMap<&str, Template> = templates.collect::<Result<_, IndexError>>()?;
        if self.max_concurrent_searches < 1 {
            return Err(IndexError::illegal_argument(
                "maxConcurrentSearchRequests must be positive",
            ));
        }
        let mut evaluation = Evaluation {
            metric: self.metric,
            asked: Vec::new(),
            failures: Vec::new(),
            max_concurrent_searches: self.max_concurrent_searches,
        };
        for request in &self.requests {
            let search = match &request.search {
                Search::Body(search) => search.clone(),
                Search::Template { id, params } => {
                    let template = templates.get(id.as_str()).ok_or_else(|| {
                        IndexError::illegal_argument(format!(
                            "[templates] has no template [{id}], which the request [{}] names",
                            request.id
                        ))
                    })?;
                    let text = template.render(&Value::Object(params.clone()), Limits::SEARCH)?;
                    // Text that is no JSON fails its request only.
                    let search = match first_value(&text) {
                        Ok(search) => search,
                        Err(error) => {
                            evaluation.failures.push((request.id.clone(), error));
                            continue;
                        }
                    };
                    let is_object = |search: &Node| search.fields().is_some();
                    let search = search.filter(is_object).ok_or_else(|| {
                        IndexError::illegal_argument(format!(
                            "The template [{id}] writes no search for the request [{}]: a search is a JSON object",
                            request.id
                        ))
                    })?;
                    request::search(Some(&search), None, None)?;
                    parse::check(&search)?;
                    search
                }
            };
            if self.metric.k < 0 {
                return Err(IndexError::illegal_argument(format!(
                    "[size] parameter cannot be negative, found [{}]",
                    self.metric.k
                )));
            }
            evaluation.add(request, search);
        }
        if evaluation.asked.is_empty() {
            return Err(IndexError::validation("no requests added"));
        }
        Ok(evaluation)
    }
}

impl Evaluation {
    /// Adds the `search` of `request`, which finds as many documents as the metric looks at and shows no more of them than
    /// the request asks for.
    fn add(&mut self, request: &Request, mut search: Node) {
        if let Kind::Object(fields) = &mut search.kind {
            fields.retain(|field| !matches!(field.name.as_str(), "size" | "_source"));
            let source = if request.summary_fields.is_empty() {
                Kind::Bool(false)
            } else {
                let names = request.summary_fields.iter().cloned();
                Kind::Array(names.map(|name| nowhere(Kind::String(name))).collect())
            };
            let size = Kind::Number(self.metric.k.into());
            for (name, kind) in [("size", size), ("_source", source)] {
                let value = nowhere(kind);
                fields.push(Field {
                    pos: value.pos,
                    name: name.to_owned(),
                    value,
                });
            }
        }
        self.asked.push((request.clone(), search.to_text()));
    }

    /// The body of the `_msearch` of all searches, each with `header`.
    #[must_use]
    pub fn searches(&self, header: &Value) -> String {
        self.asked.iter().fold(String::new(), |body, (_, search)| {
            body + &format!("{header}\n{search}\n")
        })
    }

    /// The answer, from the one of each search as `_msearch` gives it; `shown` writes an error as an answer does.
    #[must_use]
    pub fn answer(&self, responses: &[Value], shown: impl Fn(&IndexError) -> Value) -> Value {
        let mut failures: Map<String, Value> = self
            .failures
            .iter()
            .map(|(id, error)| (id.clone(), json!({"error": shown(error)["error"]})))
            .collect();
        let mut details = Map::new();
        for ((request, _), response) in self.asked.iter().zip(responses) {
            if let Some(error) = response.get("error") {
                failures.insert(request.id.clone(), json!({ "error": error }));
            } else {
                let hits = response["hits"]["hits"].as_array();
                let quality = request.quality(self.metric, hits.map_or(&[], Vec::as_slice));
                details.insert(request.id.clone(), quality);
            }
        }
        json!({"metric_score": mean(&details), "details": details, "failures": failures})
    }
}

impl Request {
    /// How well `hits` rank.
    fn quality(&self, metric: Metric, hits: &[Value]) -> Value {
        let ratings: HashMap<(&str, &str), i32> = self
            .ratings
            .iter()
            .map(|rated| ((rated.key.0.as_str(), rated.key.1.as_str()), rated.rating))
            .collect();
        let rating = |hit: &Value| {
            let key = (hit["_index"].as_str()?, hit["_id"].as_str()?);
            ratings.get(&key).copied()
        };
        let found: Vec<Option<i32>> = hits.iter().map(rating).collect();
        let all: Vec<i32> = self.ratings.iter().map(|rated| rated.rating).collect();
        let (score, details) = metric.score(&found, &all);
        let rated = hits.iter().zip(&found);
        let unrated = rated.clone().filter(|(_, rating)| rating.is_none());
        let unrated = unrated.map(|(hit, _)| json!({"_index": hit["_index"], "_id": hit["_id"]}));
        json!({
            "metric_score": score,
            "unrated_docs": unrated.collect::<Vec<_>>(),
            "hits": rated.map(|(hit, rating)| json!({"hit": hit, "rating": rating})).collect::<Vec<_>>(),
            "metric_details": details,
        })
    }
}

/// The mean score of the requests in `details`; without any, Java's `NaN`.
fn mean(details: &Map<String, Value>) -> Value {
    let mut sum = Kahan::default();
    let mut count = 0.0;
    for score in details
        .values()
        .filter_map(|quality| quality["metric_score"].as_f64())
    {
        sum.add(score);
        count += 1.0;
    }
    if count == 0.0 {
        json!("NaN")
    } else {
        json!(sum.value / count)
    }
}

/// A value that stands in no body.
fn nowhere(kind: Kind) -> Node {
    let pos = Pos { line: 1, col: 1 };
    Node {
        pos,
        end: pos,
        kind,
    }
}

#[cfg(test)]
mod tests;
