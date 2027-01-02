//! What SQL and PPL (ADR 0046, ADR 0048) share on the server: the indices a statement reads with their mappings,
//! and its searches, as the caller may run them.

use std::sync::Arc;

use axum::response::Response;
use edgewit_core::{
    catalog::IndexMeta,
    engine::Engine,
    error::IndexError,
    fields::{ID, INDEX},
    mapping::Mappings,
    restrict::restrict_meta,
    search::{self, request::SearchRequest},
    settings::Level,
    sql::{
        Failure, SqlError, dsl,
        expression::Context,
        filter::filter,
        grouped::{Grouping, Groups, hits::Hits, pushed::Pushed},
        parser::Select,
        rows,
    },
};
use serde_json::Value;

use crate::{
    cluster::{Cluster, search::error_body},
    error::OpenSearchError,
    insights::Asked,
    preference::Preference,
    search::{Sent, listening, run, scroll::Holders},
    security::restrictions::{self, Reader},
    workload::admission,
};

/// Runs a statement's searches as `reader`, here or over the nodes of `cluster`, its search errors answered as `wrap`
/// answers them.
pub(crate) struct Runner<'a> {
    pub engine: &'a Arc<Engine>,
    pub cluster: Option<&'a Arc<Cluster>>,
    pub reader: &'a Reader,
    pub wrap: fn(&Failure) -> SqlError,
    /// What the scrolls it goes through the hits with are kept in, for `owner`.
    pub held: Holders,
    pub owner: Option<String>,
    /// The name of the cluster, for `DESCRIBE`.
    pub cluster_name: &'a str,
}

pub(crate) mod counts;
pub mod datasources;
pub mod direct;
pub mod explain;
mod learn;
pub(crate) mod limits;
pub(crate) mod patience;
mod pipeline;
mod rest;
mod scan;
pub(crate) mod select;
pub mod settings;
pub mod stats;
mod subsearch;

impl Runner<'_> {
    /// `error` as the language answers it.
    pub fn error(&self, error: &IndexError) -> SqlError {
        let error = OpenSearchError::from(error.clone());
        (self.wrap)(&Failure::of(error.status().as_u16(), &error.body()))
    }

    /// The error answer `response` as the language answers it.
    pub async fn answered(&self, response: Response) -> SqlError {
        let status = response.status().as_u16();
        (self.wrap)(&Failure::of(status, &error_body(response).await))
    }

    /// The indices `expression` names, as the reader may read them, each once with its mappings.
    pub fn indices(&self, expression: &str) -> Result<Vec<(String, Mappings)>, SqlError> {
        self.metas(expression)
            .map_err(|error| self.error(&error))
            .map(|metas| {
                metas
                    .into_iter()
                    .map(|meta| (meta.name, meta.mappings))
                    .collect()
            })
    }

    fn metas(&self, expression: &str) -> Result<Vec<IndexMeta>, IndexError> {
        let catalog = self.engine.catalog();
        let metas: Vec<IndexMeta> = catalog
            .resolve_for(expression, Level::Read)?
            .iter()
            .filter_map(|name| catalog.get(name))
            .collect();
        let restrictions = self.reader.restrictions(&metas)?;
        restrictions::refuse_rollups(&metas, &restrictions)?;
        Ok(metas
            .into_iter()
            .map(|meta| restrict_meta(meta, &restrictions))
            .collect())
    }

    /// The search request `body` reads as.
    pub fn request(&self, body: &Value) -> Result<SearchRequest, SqlError> {
        let raw = body.to_string();
        let node = search::request::body(raw.as_bytes()).map_err(|error| self.error(&error))?;
        search::request::search(node.as_ref(), None, None).map_err(|error| self.error(&error))
    }

    /// The `_search` answer of `body` on `index`.
    pub async fn search(&self, index: &str, body: &Value) -> Result<Value, SqlError> {
        let parsed = self.request(body)?;
        let sent = Sent {
            index: index.to_owned(),
            raw: body.to_string().into(),
            reader: self.reader.clone(),
            preference: Preference::default(),
        };
        let joined = admission::joined(&self.held.node, index);
        let asked = Asked::new(index, &parsed, &sent.raw);
        let answer = joined.run_noted(asked, run(self.engine, self.cluster, parsed, sent));
        match answer.await {
            Ok(answer) => Ok(answer),
            Err(response) => Err(self.answered(response).await),
        }
    }

    /// The sources of the hits of an ungrouped `select`.
    pub async fn sources(
        &self,
        select: &Select,
        mappings: &Mappings,
        context: &Context,
    ) -> Result<Vec<Value>, SqlError> {
        let search = dsl::search(select, mappings, context)?;
        if !search.is_whole() {
            return self.scanned(search, select, context).await;
        }
        let answered = self.search(&select.index, &search.body).await?;
        Ok(sources(&answered))
    }

    /// The rows of a grouped `select`, typed as `grouping`: its groups as a search counts them, page by page, or from the
    /// hits.
    pub async fn grouped(
        &self,
        select: &Select,
        grouping: Grouping,
        (mappings, context): (&Mappings, Context),
    ) -> Result<Vec<Vec<Value>>, SqlError> {
        let filter = filter(select.filter.as_ref(), mappings, &context)?;
        let mut groups = Groups::default();
        if let Some(pushed) = Pushed::new(&grouping, &filter, (mappings, &context))? {
            let mut after = None;
            loop {
                let answered = self
                    .search(&select.index, &pushed.body(after.as_ref()))
                    .await?;
                after = pushed.add(&grouping, &mut groups, &context, &answered)?;
                if after.is_none() {
                    break;
                }
            }
        } else {
            let (hits, body) = Hits::new(&grouping, filter, mappings)?;
            self.each_page(&select.index, body, |page| {
                hits.add(&grouping, &mut groups, (&page, &context))?;
                Ok(false)
            })
            .await?;
        }
        // Sorting all groups takes its turn among the node's searches.
        match listening(move || grouping.rows(groups, &context)).await {
            Ok(rows) => rows,
            Err(panicked) => std::panic::resume_unwind(panicked.into_panic()),
        }
    }
}

/// The mappings of several indices as one: each top-level field as the first index that has it maps it.
pub(crate) fn merged(indices: &[(String, Mappings)]) -> Mappings {
    let mut mappings = Mappings::default();
    for (_, index) in indices {
        let new = |path: &str| {
            let name = path.split('.').next().unwrap_or(path);
            !mappings.properties.contains_key(name)
        };
        let nested = index.nested().filter(|path| new(path));
        let nested: Vec<_> = nested
            .filter_map(|path| Some((path.to_owned(), index.options.get(path)?.clone())))
            .collect();
        mappings.options.extend(nested);
        for (name, kind) in &index.properties {
            mappings
                .properties
                .entry(name.clone())
                .or_insert_with(|| kind.clone());
        }
    }
    mappings
}

/// The sources of the hits of `answered`.
fn sources(answered: &Value) -> Vec<Value> {
    let hits = answered["hits"]["hits"].as_array();
    hits.into_iter().flatten().map(source).collect()
}

/// The source of `hit`, with the metadata fields that a statement may name.
pub(crate) fn source(hit: &Value) -> Value {
    let mut source = hit["_source"].clone();
    if let Some(source) = source.as_object_mut() {
        for name in [ID, INDEX] {
            source.insert(name.to_owned(), hit[name].clone());
        }
        if let Some(score) = hit.get(rows::SCORE).filter(|score| !score.is_null()) {
            source.insert(rows::SCORE.to_owned(), score.clone());
        }
        if let Some(parts) = hit.get("highlight") {
            source.insert(rows::HIGHLIGHTED.to_owned(), parts.clone());
        }
        // The full-text functions that find the hit, where a condition computes with them.
        let matched = hit["matched_queries"].as_array().into_iter().flatten();
        for name in matched.filter_map(Value::as_str) {
            source.insert(name.to_owned(), true.into());
        }
    }
    source
}

#[cfg(test)]
mod tests;
