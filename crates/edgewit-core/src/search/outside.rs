//! Queries on documents that name fields of their `nested` objects (ADR 0241). The columns and terms of a document have
//! the values of all its objects, which `search::nested` looks for candidates by. A query outside of `nested` finds none
//! of them, unless `include_in_parent` or `include_in_root` gives them to the document.

use tantivy::query::EmptyQuery;

use super::{
    compile::{self, Compiled, Context},
    multi_match,
    nested::candidates,
    query::{Bool, Query},
};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
};

/// Marks the clauses of `query`, which runs on documents with `mappings`, that read a field no document has.
pub fn mark(query: &mut Query, mappings: &Mappings) {
    match query {
        Query::Outside(_) | Query::Nested(_) => {}
        Query::AllFields(query) => mark(query, mappings.all_fields()),
        Query::Bool(bool) => {
            let clauses = [
                &mut bool.must,
                &mut bool.filter,
                &mut bool.should,
                &mut bool.must_not,
            ];
            let clauses = clauses.into_iter().flatten();
            clauses.for_each(|clause| mark(clause, mappings));
        }
        Query::DisMax { queries, .. } => {
            for query in queries {
                mark(query, mappings);
            }
        }
        Query::ConstantScore { filter, .. } => mark(filter, mappings),
        Query::Related(related) => mark(&mut related.query, mappings),
        Query::ScriptScore(scored) => mark(&mut scored.query, mappings),
        Query::Ltr(ltr) => {
            for query in ltr.queries_mut() {
                mark(query, mappings);
            }
        }
        Query::Boosting(boosting) => {
            mark(&mut boosting.positive, mappings);
            mark(&mut boosting.negative, mappings);
        }
        Query::FunctionScore(scored) => {
            mark(&mut scored.query, mappings);
            let filters = scored
                .functions
                .iter_mut()
                .filter_map(|function| function.filter.as_mut());
            filters.for_each(|filter| mark(filter, mappings));
        }
        leaf => {
            if let Query::Knn(knn) = leaf
                && let Some(filter) = &mut knn.filter
            {
                mark(filter, mappings);
            }
            if !is_held(leaf, mappings) {
                let inner = std::mem::replace(leaf, Query::MatchNone);
                *leaf = Query::Outside(Box::new(inner));
            }
        }
    }
}

/// Whether a document has every field that the clause `leaf` reads.
fn is_held(leaf: &Query, mappings: &Mappings) -> bool {
    let all = |fields: &[(String, f32)]| fields.iter().all(|(field, _)| mappings.holds("", field));
    match leaf {
        // The search for vectors knows whose they are, and the fields of a text are marked when it is read.
        Query::Knn(_) | Query::QueryString(_) => true,
        Query::MultiMatch(query) => all(&multi_match::expand(mappings, &query.fields)),
        Query::CombinedFields(query) => {
            query.fields.is_empty() || all(&multi_match::expand(mappings, &query.fields))
        }
        Query::CombinedWord(query) => all(&query.fields),
        Query::MoreLikeThis(query) => {
            let mut named = query.fields.iter().flatten();
            named.all(|field| mappings.holds("", field))
        }
        Query::Blended(query) => all(&query.fields),
        Query::Fuzzy(query) => all(&query.fields),
        Query::Exists { field, .. } if is_group(mappings, field) => {
            leaves(mappings, field).all(|leaf| mappings.holds("", &leaf))
        }
        leaf => {
            let read = candidates::reads(leaf).unwrap_or_default();
            read.iter().all(|field| mappings.holds("", field))
        }
    }
}

/// Whether `path` stands for several fields: it is a pattern, or an object.
fn is_group(mappings: &Mappings, path: &str) -> bool {
    path.contains('*') || matches!(fields::lookup(mappings, path), Some(FieldType::Object(_)))
}

/// The fields that `path`, a pattern or an object, stands for.
fn leaves(mappings: &Mappings, path: &str) -> impl Iterator<Item = String> {
    let pattern = if path.contains('*') {
        path.to_owned()
    } else {
        format!("{path}.*")
    };
    let expanded = multi_match::expand(mappings, &[(pattern, 1.0)]);
    expanded.into_iter().map(|(leaf, _)| leaf)
}

/// What is left of the clause `leaf` on the fields that documents have; `None` when that is nothing.
fn held(leaf: &Query, mappings: &Mappings) -> Option<Query> {
    let mut left = leaf.clone();
    let fields = match &mut left {
        Query::Exists { field, boost } => {
            let held = leaves(mappings, field).filter(|leaf| mappings.holds("", leaf));
            let should: Vec<Query> = held
                .map(|field| Query::Exists { field, boost: 1.0 })
                .collect();
            return (!should.is_empty()).then(|| Query::ConstantScore {
                filter: Box::new(Query::Bool(Bool {
                    should,
                    boost: 1.0,
                    ..Bool::default()
                })),
                boost: *boost,
            });
        }
        Query::MultiMatch(query) => {
            query.lenient = Some(multi_match::lenient(query));
            query.fields = multi_match::expand(mappings, &query.fields);
            &mut query.fields
        }
        Query::CombinedFields(query) => {
            query.fields = multi_match::expand(mappings, &query.fields);
            &mut query.fields
        }
        Query::MoreLikeThis(query) => {
            let fields = query.fields.as_mut()?;
            fields.retain(|field| mappings.holds("", field));
            return (!fields.is_empty()).then_some(left);
        }
        Query::CombinedWord(query) => &mut query.fields,
        Query::Blended(query) => &mut query.fields,
        Query::Fuzzy(query) => &mut query.fields,
        _ => return None,
    };
    fields.retain(|(field, _)| mappings.holds("", field));
    (!fields.is_empty()).then_some(left)
}

/// The clause `leaf`, which [`mark`] marked, on a shard.
///
/// # Errors
///
/// Those that it has on all its fields.
pub fn compile(ctx: &Context<'_>, leaf: &Query) -> Result<Compiled, IndexError> {
    compile::compile(leaf, ctx)?;
    match held(leaf, ctx.mappings) {
        Some(held) => compile::compile(&held, ctx),
        None => Ok(Box::new(EmptyQuery)),
    }
}

#[cfg(test)]
mod tests;
