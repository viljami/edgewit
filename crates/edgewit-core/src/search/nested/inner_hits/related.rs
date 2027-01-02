//! The inner hits of `has_child` and `has_parent` (ADR 0232): the children of a hit, or its parent, that match the inner
//! query. They are documents, so a search of their own finds them.

use serde_json::{Map, Value};
use tantivy::{DocAddress, TantivyDocument, schema::Value as _};

use super::{CHECKED, Holder, max_score, named, response};
use crate::{
    error::IndexError,
    search::{
        self, Target, aliased,
        annotate::Explain,
        column::Columns,
        compile::Context,
        query::{Bool, Query},
        related::{Related, Side},
        request::{SearchRequest, is_default},
    },
};

/// Those of `query` for the hit at `address`, by name.
pub(super) fn of(
    ctx: &Context<'_>,
    target: &Target,
    query: &Query,
    address: DocAddress,
) -> Result<Map<String, Value>, IndexError> {
    let query = &*aliased::query(query, ctx.mappings, Some(ctx.names));
    let mut all = Map::new();
    for (name, (holder, inner)) in named(query, CHECKED)? {
        let Holder::Related(related) = holder else {
            continue;
        };
        let Some(own) = own(ctx, related, address)? else {
            all.insert(name.to_owned(), response(&inner.request, &[], &[]));
            continue;
        };
        let asked = SearchRequest {
            query: own,
            track_total_hits: Some(u64::MAX),
            // Not the clause that keeps to the relatives.
            explain: match inner.request.explain {
                Explain::No => Explain::No,
                _ => Explain::Of(related.query.clone()),
            },
            ..inner.request.clone()
        };
        let mut found = search::search(std::slice::from_ref(target), &asked)?;
        if !is_default(&asked.sort) {
            for hit in &mut found.hits {
                hit["_score"] = Value::Null;
            }
        }
        let shown = serde_json::json!({"hits": {
            "total": {"value": found.total.map_or(0, |(total, _)| total), "relation": "eq"},
            "max_score": max_score(&asked, found.max_score),
            "hits": found.hits,
        }});
        all.insert(name.to_owned(), shown);
    }
    Ok(all)
}

/// The inner query of `related` for the relatives of the document at `address` alone; `None` when it has none.
fn own(
    ctx: &Context<'_>,
    related: &Related,
    address: DocAddress,
) -> Result<Option<Query>, IndexError> {
    let Some(join) = ctx.mappings.join() else {
        return Ok(None);
    };
    let Some(parent) = related.parent(&join) else {
        return Ok(None);
    };
    let ids = join.ids(parent);
    let of_parent = |id: String| Query::Ids {
        values: vec![id],
        boost: 1.0,
    };
    let relative = match related.side {
        Side::Children { .. } => Query::Term {
            field: ids,
            value: id(ctx, address)?.into(),
            boost: 1.0,
        },
        Side::Parent | Side::ParentOf => {
            let reader = ctx.searcher.segment_reader(address.segment_ord);
            let columns = Columns::open(reader, &ids).map_err(io)?;
            match columns.texts(address.doc_id).pop() {
                Some(id) => of_parent(id),
                None => return Ok(None),
            }
        }
    };
    Ok(Some(Query::Bool(Bool {
        must: vec![related.on_own(ctx, (join.field, parent), false)],
        filter: vec![relative],
        boost: 1.0,
        ..Bool::default()
    })))
}

fn id(ctx: &Context<'_>, address: DocAddress) -> Result<String, IndexError> {
    let doc: TantivyDocument = ctx.searcher.doc(address).map_err(io)?;
    let id = doc.get_first(ctx.schema.id).and_then(|id| id.as_str());
    Ok(id.unwrap_or_default().to_owned())
}

fn io(err: tantivy::TantivyError) -> IndexError {
    std::io::Error::other(err).into()
}
