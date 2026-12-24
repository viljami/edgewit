//! What a hit shows of the `percolate` queries that found it: `_percolator_document_slot`, the places of the documents that its
//! saved query matches, and with `highlight` the words in them that it looks for.

use serde_json::{Map, Value, json};
use tantivy::DocAddress;

use super::{Documents, Percolate, saved};
use crate::{
    error::IndexError,
    search::{
        compile::Context,
        highlight::{Highlight, Marker},
        query::Query,
    },
    stop,
};

const SLOT: &str = "_percolator_document_slot";

/// Adds to each of `hits`, the documents at `addresses`, what the `percolate` queries in `query` say of it.
///
/// # Errors
///
/// Those of the queries.
pub fn add(
    ctx: &Context<'_>,
    query: &Query,
    highlight: Option<&Highlight>,
    hits: &mut [(DocAddress, &mut Value)],
) -> Result<(), IndexError> {
    let mut queries = Vec::new();
    collect(query, &mut queries);
    let is_only = queries.len() == 1;
    for query in queries {
        let documents = Documents::read(ctx, query)?;
        let path = ctx.mappings.target(&query.field);
        let name = query.name.as_deref().unwrap_or(&query.field);
        for (address, hit) in &mut *hits {
            stop::check()?;
            let Some(saved) = saved::at(ctx, *address, &path)? else {
                continue;
            };
            let mut slots = Vec::new();
            documents.each_match(ctx, &saved, false, &mut |slot, _| slots.push(slot))?;
            if slots.is_empty() {
                continue;
            }
            let field = if is_only {
                SLOT.to_owned()
            } else {
                format!("{SLOT}_{name}")
            };
            hit["fields"][field] = json!(slots);
            let Some(highlight) = highlight else {
                continue;
            };
            let marker = Marker::new(highlight, &saved, ctx.mappings);
            for slot in slots {
                let source = query.documents.get(slot as usize);
                let source = source.and_then(|source| serde_json::from_str(source).ok());
                let mut words = Map::new();
                marker.mark((&source.unwrap_or(Value::Null), slot), &mut words)?;
                let mut before = String::new();
                if !is_only {
                    before = format!("{name}_");
                }
                if query.documents.len() > 1 {
                    before = format!("{before}{slot}_");
                }
                for (part, fields) in words {
                    for (field, texts) in fields.as_object().into_iter().flatten() {
                        hit[&part][format!("{before}{field}")] = texts.clone();
                    }
                }
            }
        }
    }
    Ok(())
}

/// The `percolate` queries that take part in finding what `query` finds.
fn collect<'q>(query: &'q Query, found: &mut Vec<&'q Percolate>) {
    match query {
        Query::Percolate(query) => found.push(query),
        Query::Bool(bool) => {
            let clauses = [&bool.must, &bool.filter, &bool.should];
            let clauses = clauses.into_iter().flatten();
            clauses.for_each(|query| collect(query, found));
        }
        Query::DisMax { queries, .. } => queries.iter().for_each(|query| collect(query, found)),
        Query::ConstantScore { filter, .. } => collect(filter, found),
        Query::FunctionScore(query) => collect(&query.query, found),
        Query::ScriptScore(query) => collect(&query.query, found),
        Query::Boosting(query) => collect(&query.positive, found),
        _ => {}
    }
}

/// Whether `query` has any for [`add`].
#[must_use]
pub fn is_in(query: &Query) -> bool {
    let mut found = Vec::new();
    collect(query, &mut found);
    !found.is_empty()
}
