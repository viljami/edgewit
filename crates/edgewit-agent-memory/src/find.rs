//! The searches for facts: by meaning, or by meaning and words.

use edgewit_ml::{
    Refusal,
    fields::{object, text, texts},
};
use serde_json::{Value, json};

use crate::{
    CONTAINER, EMBEDDING, MEMORY, NAMESPACE, OWNER, TAGS, Words,
    config::{Config, Embedding},
    decide::Source,
    read::{fraction, number},
};

const MOST: i64 = 10_000;

/// How two searches are put together that do not say it.
const HALF: f64 = 0.5;

/// A search.
#[derive(Debug, Clone, PartialEq)]
pub struct Ask {
    query: String,
    /// How many facts it finds.
    k: i64,
    min_score: Option<f64>,
    /// What the facts have to match besides.
    pub filter: Option<Value>,
    namespace: Words,
    tags: Words,
    /// What words and meaning count.
    weights: (f64, f64),
}

impl Ask {
    /// The search that `body` describes.
    ///
    /// # Errors
    ///
    /// Something in it cannot be used.
    pub fn read(body: &Value) -> Result<Self, Refusal> {
        let fields = object(body, "search")?;
        let query = text(fields, "query")?.filter(|query| !query.trim().is_empty());
        let query = query.ok_or_else(|| Refusal::bad("query cannot be null or blank"))?;
        let k = number(fields, "k")?.unwrap_or(10);
        if !(1..=MOST).contains(&k) {
            let reason = format!("k must be between 1 and {MOST}");
            return Err(Refusal::bad(reason));
        }
        let weight = |name| Ok::<_, Refusal>(fraction(fields, name)?.unwrap_or(HALF));
        let (words, meaning) = (weight("bm25_weight")?, weight("neural_weight")?);
        if ![words, meaning]
            .iter()
            .all(|weight| (0.0..=1.0).contains(weight))
        {
            return Err(Refusal::bad(
                "bm25_weight and neural_weight must be between 0.0 and 1.0",
            ));
        }
        let sum = words + meaning;
        if (sum - 1.0).abs() > 0.001 {
            return Err(Refusal::bad(format!(
                "bm25_weight and neural_weight must sum to 1.0, got {sum}"
            )));
        }
        let filter = fields.get("filter").filter(|filter| !filter.is_null());
        Ok(Self {
            query,
            k,
            min_score: fraction(fields, "min_score")?,
            filter: filter.cloned(),
            namespace: texts(fields, NAMESPACE)?.unwrap_or_default(),
            tags: texts(fields, TAGS)?.unwrap_or_default(),
            weights: (words, meaning),
        })
    }

    /// The queries that the facts have to match: those of `container`, and what `own` allows.
    fn filters(&self, container: &str, own: Option<Value>) -> Vec<Value> {
        let mut filters = within(NAMESPACE, &self.namespace);
        filters.extend(within(TAGS, &self.tags));
        filters.push(json!({"term": {CONTAINER: container}}));
        filters.extend(own);
        filters.extend(self.filter.clone());
        filters
    }

    fn body(&self, query: &Value) -> Value {
        let mut body = json!({
            "query": query, "size": self.k, "_source": {"excludes": [EMBEDDING]},
        });
        if let Some(least) = self.min_score {
            body["min_score"] = least.into();
        }
        body
    }

    /// The search by meaning; `None` without a model for that.
    #[must_use]
    pub fn semantic(&self, config: &Config, container: &str, own: Option<Value>) -> Option<Value> {
        let filters = self.filters(container, own);
        by_meaning(config, &self.query, self.k, &filters).map(|query| self.body(&query))
    }

    /// The search by meaning and words; `None` without a model for that.
    #[must_use]
    pub fn hybrid(&self, config: &Config, container: &str, own: Option<Value>) -> Option<Value> {
        let filters = self.filters(container, own);
        let meaning = by_meaning(config, &self.query, self.k, &[])?;
        let mut body = self.body(&json!({"hybrid": {
            "queries": [{"match": {MEMORY: self.query}}, meaning],
            "filter": {"bool": {"filter": filters}},
        }}));
        let weights = [self.weights.0, self.weights.1];
        body["search_pipeline"] = json!({"phase_results_processors": [{"normalization-processor": {
            "normalization": {"technique": "min_max"},
            "combination": {"technique": "arithmetic_mean", "parameters": {"weights": weights}},
        }}]});
        Some(body)
    }
}

/// A query for each of `words` in the field `name`.
fn within(name: &str, words: &Words) -> Vec<Value> {
    let queries = words
        .iter()
        .map(|(key, word)| json!({"term": {format!("{name}.{key}"): word}}));
    queries.collect()
}

/// The query for the `k` facts that mean the most like `text`, among those that match all of `filters`.
fn by_meaning(config: &Config, text: &str, k: i64, filters: &[Value]) -> Option<Value> {
    let (model, embedding) = config.embedding.as_ref()?;
    let mut asked = json!({"query_text": text, "model_id": model});
    Some(match embedding {
        Embedding::Dense(_) => {
            asked["k"] = k.into();
            if !filters.is_empty() {
                asked["filter"] = json!({"bool": {"filter": filters}});
            }
            json!({"neural": {EMBEDDING: asked}})
        }
        Embedding::Sparse => {
            let query = json!({"neural_sparse": {EMBEDDING: asked}});
            if filters.is_empty() {
                query
            } else {
                json!({"bool": {"must": [query], "filter": filters}})
            }
        }
    })
}

/// The searches for what a container knows already that is like the new `facts` of `source`.
#[must_use]
pub fn like_facts(config: &Config, source: Source<'_>, facts: &[String]) -> Vec<Value> {
    let mut filters = within(NAMESPACE, source.space);
    filters.extend([
        json!({"term": {"namespace_size": source.space.len()}}),
        json!({"term": {"strategy_id": source.strategy.id}}),
        json!({"term": {CONTAINER: source.container}}),
    ]);
    filters.extend(source.owner.map(|owner| json!({"term": {OWNER: owner}})));
    let most = config.facts();
    let size = i64::try_from(most).unwrap_or_default();
    let facts = facts.iter().take(most);
    let searches = facts.filter_map(|fact| {
        let query = by_meaning(config, fact, size, &filters)?;
        Some(json!({"query": query, "size": size, "_source": {"excludes": [EMBEDDING]}}))
    });
    searches.collect()
}

#[cfg(test)]
mod tests;
