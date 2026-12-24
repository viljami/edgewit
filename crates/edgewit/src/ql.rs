//! What SQL and PPL (ADR 0046, ADR 0048) share on the server: the indices a statement reads with their mappings,
//! and its searches, as the caller may run them.

use edgewit_core::{
    engine::Engine,
    error::IndexError,
    fields::{ID, INDEX},
    mapping::Mappings,
    search::{self, request::SearchRequest},
    sql::{SqlError, dsl, grouped, parser::Select, rows::Column},
};
use serde_json::Value;

use crate::{
    error::OpenSearchError,
    search::{Searched, answer},
    security::restrictions::{self, Reader},
};

/// Runs a statement's searches as `reader`, its engine errors answered as `wrap` answers them.
pub(crate) struct Runner<'a> {
    pub engine: &'a Engine,
    pub reader: &'a Reader,
    pub wrap: fn(&IndexError, u16) -> SqlError,
}

impl Runner<'_> {
    /// `error` as the language answers it.
    pub fn error(&self, error: &IndexError) -> SqlError {
        let status = OpenSearchError::from(error.clone()).status().as_u16();
        (self.wrap)(error, status)
    }

    /// The indices `expression` names, as the reader may read them, each once with its mappings.
    pub fn indices(&self, expression: &str) -> Result<Vec<(String, Mappings)>, SqlError> {
        let (targets, _) = restrictions::targets(self.engine, self.reader, expression)
            .map_err(|error| self.error(&error))?;
        let mut indices: Vec<(String, Mappings)> = Vec::new();
        for (meta, _) in targets {
            if !indices.iter().any(|(name, _)| *name == meta.name) {
                indices.push((meta.name.clone(), meta.mappings.clone()));
            }
        }
        Ok(indices)
    }

    /// The search request `body` reads as.
    pub fn request(&self, body: &Value) -> Result<SearchRequest, SqlError> {
        let raw = body.to_string();
        let node = search::request::body(raw.as_bytes()).map_err(|error| self.error(&error))?;
        search::request::search(node.as_ref(), None, None).map_err(|error| self.error(&error))
    }

    /// The `_search` answer of `body` on `index`.
    pub fn search(&self, index: &str, body: &Value) -> Result<Value, SqlError> {
        let raw = body.to_string();
        let mut parsed = self.request(body)?;
        let searched = Searched {
            index,
            reader: self.reader,
            only: &crate::preference::Only::default(),
        };
        answer(self.engine, &searched, &mut parsed, raw.as_bytes())
            .map_err(|error| self.error(&error))
    }

    /// The sources of the hits of an ungrouped `select`.
    pub fn sources(&self, select: &Select, mappings: &Mappings) -> Result<Vec<Value>, SqlError> {
        let answered = self.search(&select.index, &dsl::body(select, mappings)?)?;
        Ok(answered["hits"]["hits"]
            .as_array()
            .map(|hits| hits.iter().map(source).collect())
            .unwrap_or_default())
    }

    /// The rows of a grouped `select`: its groups, pass by pass and page by page.
    pub fn grouped(
        &self,
        select: &Select,
        columns: &[Column],
        mappings: &Mappings,
    ) -> Result<Vec<Vec<Value>>, SqlError> {
        let aggregates = grouped::aggregates(select);
        let mut groups = Vec::new();
        for missing in grouped::passes(select) {
            let mut after = None;
            loop {
                let body = grouped::body(select, &aggregates, mappings, &missing, after.as_ref())?;
                let answered = self.search(&select.index, &body)?;
                let (page, next) = grouped::page(select, &aggregates, &missing, &answered);
                groups.extend(page);
                match next {
                    Some(key) => after = Some(key),
                    None => break,
                }
            }
        }
        Ok(grouped::rows(
            select,
            columns,
            &aggregates,
            mappings,
            &groups,
        ))
    }
}

/// The mappings of several indices as one: each top-level field as the first index that has it maps it.
pub(crate) fn merged(indices: &[(String, Mappings)]) -> Mappings {
    let mut mappings = Mappings::default();
    for (_, index) in indices {
        for (name, kind) in &index.properties {
            mappings
                .properties
                .entry(name.clone())
                .or_insert_with(|| kind.clone());
        }
    }
    mappings
}

/// The source of `hit`, with the metadata fields that a statement may name.
fn source(hit: &Value) -> Value {
    let mut source = hit["_source"].clone();
    if let Some(source) = source.as_object_mut() {
        for name in [ID, INDEX] {
            source.insert(name.to_owned(), hit[name].clone());
        }
    }
    source
}
