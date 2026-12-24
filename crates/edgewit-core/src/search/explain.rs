//! `_explain` (ADR 0045): whether one document matches a query, and how its score is computed, as Lucene's
//! explanation tree.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/explain/>

use num_traits::AsPrimitive;
use serde_json::{Map, Value, json};
use tantivy::{
    DocAddress, DocId, DocSet, SegmentReader, TERMINATED, Term,
    query::{EnableScoring, Explanation},
    schema::IndexRecordOption,
};

use super::{
    Filters, aliased, clauses,
    column::Columns,
    combined_fields, compile,
    describe::{describe, expanded},
    filtered,
    match_none::REASON,
    nested::Nesting,
    now,
    query::Query,
    related::Related,
    sort::score_value,
};
use crate::{catalog::IndexMeta, error::IndexError, mapping::Mappings, shard::Shard, stop};

/// Document `id` of `shard` against `query` (through `meta`'s alias filter): `None` when the document is not
/// there, else whether it matches and the explanation.
///
/// # Errors
///
/// When the query does not build on the index, or the shard cannot be read.
pub fn explain(
    meta: &IndexMeta,
    shard: &Shard,
    query: &Query,
    filters: &Filters,
    id: &str,
) -> Result<Option<(bool, Value)>, IndexError> {
    let query = &*filtered(query, filters, &meta.name);
    let searcher = shard.searcher();
    let one = [Query::Ids {
        values: vec![id.to_owned()],
        boost: 1.0,
    }];
    let ctx = compile::Context {
        nesting: Nesting::default().within(&one),
        ..compile::Context::of((meta, shard), &searcher, now())
    };
    // A query that does not build is refused, whether the document is there or not.
    clauses::compile(query, &ctx)?;
    let Some(address) = find(&searcher, &Term::from_field_text(ctx.schema.id, id)).map_err(io)?
    else {
        return Ok(None);
    };
    at(&ctx, query, address).map(Some)
}

/// Whether the document at `address` matches `query` on the shard of `ctx`, and why.
///
/// # Errors
///
/// Those of the query.
pub fn at(
    ctx: &compile::Context<'_>,
    query: &Query,
    address: DocAddress,
) -> Result<(bool, Value), IndexError> {
    let (searcher, mappings) = (ctx.searcher, ctx.mappings);
    let query = &*aliased::query(query, mappings, Some(ctx.names));
    let compiled = clauses::compile(query, ctx)?;
    let weight = compiled
        .weight(EnableScoring::enabled_from_searcher(searcher))
        .map_err(io)?;
    let query = &*expanded(query, ctx);
    let reader = searcher.segment_reader(address.segment_ord);
    let doc = address.doc_id;
    let explained = weight.explain(reader, doc);
    // It matches, but its score cannot be told.
    stop::check()?;
    Ok(match explained {
        Ok(explanation) => (true, shown(query, mappings, tree(&explanation))),
        Err(_) => (
            false,
            json!({
                "value": 0.0,
                "description": match query {
                    Query::MatchNone => REASON.to_owned(),
                    Query::Related(related) => unrelated(related, ctx, reader, doc)?,
                    Query::Intervals(_) => "no matching intervals".to_owned(),
                    Query::Span(_) => "no matching term".to_owned(),
                    Query::CombinedFields(query) if combined_fields::is_one_word(mappings, query) => {
                        "no matching term".to_owned()
                    }
                    _ => format!("{} doesn't match id {doc}", describe(query, mappings)),
                },
                "details": [],
            }),
        ),
    })
}

/// Why Lucene says that `doc` is none of those that `related` finds.
fn unrelated(
    related: &Related,
    ctx: &compile::Context<'_>,
    reader: &SegmentReader,
    doc: DocId,
) -> Result<String, IndexError> {
    let join = ctx.mappings.join();
    let ids = join.and_then(|join| Some(join.ids(related.parent(&join)?)));
    let id = match ids {
        Some(ids) => Columns::open(reader, &ids).map_err(io)?.texts(doc).pop(),
        None => None,
    };
    Ok(id.map_or_else(
        || "Not a match".to_owned(),
        |id| format!("Not a match, join value {id}"),
    ))
}

fn io(err: tantivy::TantivyError) -> IndexError {
    IndexError::from(std::io::Error::other(err))
}

/// A leaf's description as Lucene's query shows it, where Edgewit's own scorer has no details to give: a `bool` of
/// one `filter` clause is that clause, scoring 0.
fn shown(query: &Query, mappings: &Mappings, mut tree: Value) -> Value {
    let details = tree["details"].as_array();
    // Lucene shows nothing for a `knn`, so what found it is said.
    // And for a query of related documents, the id they share; for a `percolate`, its name.
    if matches!(
        query,
        Query::Knn(_) | Query::Related(_) | Query::Percolate(_)
    ) || details.is_some_and(|details| !details.is_empty())
    {
        return tree;
    }
    tree["description"] = match query {
        Query::Bool(inner)
            if inner.must.is_empty() && inner.should.is_empty() && inner.must_not.is_empty() =>
        {
            match inner.filter.as_slice() {
                [only] => format!("{}^0.0", describe(only, mappings)).into(),
                _ => describe(query, mappings).into(),
            }
        }
        _ => describe(query, mappings).into(),
    };
    tree
}

/// The live document holding `term`.
fn find(searcher: &tantivy::Searcher, term: &Term) -> tantivy::Result<Option<DocAddress>> {
    for (ord, reader) in searcher.segment_readers().iter().enumerate() {
        let index = reader.inverted_index(term.field())?;
        let Some(mut postings) = index.read_postings(term, IndexRecordOption::Basic)? else {
            continue;
        };
        let mut doc = postings.doc();
        while doc != TERMINATED {
            if reader
                .alive_bitset()
                .is_none_or(|alive| alive.is_alive(doc))
            {
                let ord = u32::try_from(ord).unwrap_or(u32::MAX);
                return Ok(Some(DocAddress::new(ord, doc)));
            }
            doc = postings.advance();
        }
    }
    Ok(None)
}

/// An explanation as `_explain` shows it: `value`, `description` and `details`, document counts as whole numbers.
#[must_use]
pub fn tree(explanation: &Explanation) -> Value {
    let Ok(Value::Object(fields)) = serde_json::to_value(explanation) else {
        return Value::Null;
    };
    node(fields)
}

fn node(mut fields: Map<String, Value>) -> Value {
    let description = fields.remove("description").unwrap_or_default();
    let mut value = fields.remove("value").unwrap_or_default();
    let counted = description
        .as_str()
        .is_some_and(|text| text.starts_with("n, ") || text.starts_with("N, "));
    if let Some(number) = value.as_f64() {
        let number: f32 = number.as_();
        value = if counted {
            let count: u64 = number.round().as_();
            json!(count)
        } else {
            score_value(number)
        };
    }
    let details: Vec<Value> = match fields.remove("details") {
        Some(Value::Array(details)) => details
            .into_iter()
            .map(|detail| match detail {
                Value::Object(fields) => node(fields),
                other => other,
            })
            .collect(),
        _ => Vec::new(),
    };
    json!({"value": value, "description": description, "details": details})
}

#[cfg(test)]
mod tests;
