//! `knn` inside `nested`: the documents whose objects have the nearest vectors, each scored by its nearest object.
//!
//! The columns of a shard have the vectors of a document's objects one after the other, so its nearest documents are found
//! there, once for a query. Only their objects are then read, and compared again.

use std::sync::{Arc, Mutex, PoisonError};

use tantivy::DocAddress;

use super::{
    Knn, among,
    scan::{Nearest, Scan},
};
use crate::{
    breaker::{self, Charge, Held},
    error::IndexError,
    search::{
        compile::{self, Context},
        nested::{
            Nested, Nesting, ScoreMode, candidates,
            objects::{self, Objects, Reading},
        },
        query::{Bool, Query},
    },
};

/// Documents, in order.
type Documents = Arc<Vec<DocAddress>>;

/// The nearest documents of the `knn` queries inside a `nested` query, each found when it is first asked for.
pub struct Near<'a> {
    /// The shard.
    ctx: Context<'a>,
    found: Found,
}

/// The documents found for each query so far, for the [`Near`]s of one search to share.
#[derive(Clone, Default)]
pub struct Found(Arc<Mutex<Vec<(Knn, Documents, Held)>>>);

impl<'a> Near<'a> {
    #[must_use]
    pub fn new(ctx: &Context<'a>, found: Found) -> Self {
        Self {
            ctx: Context {
                nesting: Nesting::default(),
                profile: None,
                ..*ctx
            },
            found,
        }
    }

    fn documents(&self, query: &Knn, scan: &Scan<'_>, path: &str) -> Result<Documents, IndexError> {
        let mut found = self.found.0.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, documents, _)) = found.iter().find(|(known, ..)| known == query) {
            return Ok(Arc::clone(documents));
        }
        let nearest = match of_objects(query, path) {
            Some(filter) => with_objects(&self.ctx, query, (scan, filter), path)?,
            None => among(&self.ctx, query, scan)?,
        };
        let charge = Charge::new();
        breaker::grew(size_of_val(nearest.as_slice()));
        charge.check("the nearest vectors")?;
        let documents = Arc::new(nearest.into_iter().map(|(at, _)| at).collect());
        found.push((query.clone(), Arc::clone(&documents), charge.keep()));
        Ok(documents)
    }
}

/// The filter of `query` when it chooses among the objects at `path`, not among documents.
fn of_objects<'q>(query: &'q Knn, path: &str) -> Option<&'q Query> {
    match query.filter.as_deref() {
        Some(Query::Nested(nested)) if nested.path == path => Some(&nested.query),
        _ => None,
    }
}

/// The documents with the nearest objects at `path`, for the `nested` query around `query`.
///
/// # Errors
///
/// Those of the filter, and the memory limit's.
pub fn parents(
    ctx: &Context<'_>,
    query: &Knn,
    scan: &Scan<'_>,
    path: &str,
) -> Result<Documents, IndexError> {
    match ctx.nesting.near() {
        Some(near) => near.documents(query, scan, path),
        None => Near::new(ctx, Found::default()).documents(query, scan, path),
    }
}

/// The nearest documents by those of their objects at `path` that match `filter`.
fn with_objects(
    ctx: &Context<'_>,
    query: &Knn,
    (scan, filter): (&Scan<'_>, &Query),
    path: &str,
) -> Result<Vec<(DocAddress, f32)>, IndexError> {
    let with_vector = Query::Exists {
        field: query.field.clone(),
        boost: 1.0,
    };
    let among = Nested {
        path: path.to_owned(),
        query: Box::new(Query::Bool(Bool {
            filter: vec![filter.clone(), with_vector],
            boost: 1.0,
            ..Bool::default()
        })),
        score_mode: ScoreMode::None,
        ignore_unmapped: false,
        inner_hits: None,
        boost: 1.0,
    };
    let read = Reading {
        query: &among,
        scored: false,
        scripted: false,
        shown: None,
    };
    let shown = ctx.role.map(|role| shown(ctx, role, &among)).transpose()?;
    let mut nearest = Nearest::new(scan.most);
    objects::each(ctx, &read, shown.as_deref(), &mut |ctx, objects| {
        for of_one in matching(ctx, scan, Some(filter))?.chunk_by(same_document(objects)) {
            let distances = of_one.iter().map(|(_, distance)| *distance);
            let document = objects.document(of_one[0].0.doc_id);
            nearest.take(document, distances.fold(f32::INFINITY, f32::min));
        }
        Ok(())
    })?;
    nearest.in_order()
}

/// The documents that `role` shows and whose objects may match `among`, in order.
fn shown(ctx: &Context<'_>, role: &Query, among: &Nested) -> Result<Vec<DocAddress>, IndexError> {
    let shown = candidates::matching(&ctx.unscored(), role)?;
    let mut found = candidates::find(ctx, vec![candidates::relaxed(ctx, &among.query)?])?;
    found.retain(|at| shown.binary_search(at).is_ok());
    Ok(found)
}

/// The objects that match `filter` and have a vector that `scan` takes, in order, each with its distance.
fn matching(
    ctx: &Context<'_>,
    scan: &Scan<'_>,
    filter: Option<&Query>,
) -> Result<Vec<(DocAddress, f32)>, IndexError> {
    let filter = filter.map(|filter| compile::compile(filter, &ctx.unscored()));
    let every = Scan {
        most: None,
        first: None,
        ..*scan
    };
    every.run(ctx.searcher, filter.transpose()?.as_ref())
}

fn same_document(objects: &Objects) -> impl Fn(&(DocAddress, f32), &(DocAddress, f32)) -> bool {
    |a, b| objects.document(a.0.doc_id) == objects.document(b.0.doc_id)
}

/// Of `objects`, those of the nearest documents: of each the nearest object, or all of them with `expand_nested_docs` or a
/// limit.
///
/// # Errors
///
/// Those of [`parents`].
pub fn nearest(
    ctx: &Context<'_>,
    query: &Knn,
    scan: &Scan<'_>,
    objects: &Objects,
) -> Result<Vec<(DocAddress, f32)>, IndexError> {
    let documents = match ctx.nesting.near() {
        Some(near) => Some(near.documents(query, scan, objects.path())?),
        None => None,
    };
    let filter = of_objects(query, objects.path());
    let mut found = matching(ctx, scan, filter)?;
    if let Some(documents) = documents {
        found.retain(|(at, _)| {
            documents
                .binary_search(&objects.document(at.doc_id))
                .is_ok()
        });
    }
    if query.expand_nested_docs || scan.most.is_none() {
        return Ok(found);
    }
    let of_each = found.chunk_by(same_document(objects));
    let nearest = of_each.filter_map(|of_one| of_one.iter().min_by(|a, b| a.1.total_cmp(&b.1)));
    Ok(nearest.copied().collect())
}
