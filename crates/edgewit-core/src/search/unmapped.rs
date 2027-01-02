//! The fields that a search names and the index does not have. They have no values, unless the index says with
//! `index.query.parse.allow_unmapped_fields` that nobody may ask for them (ADR 0287), as in the queries of a
//! `percolator` field.

use super::{
    aliased,
    compile::{Context, shard_error},
    derived,
    nested::candidates,
    query::Query,
    query_string,
    request::SearchRequest,
};
use crate::{
    aggs::request::Agg,
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
};

/// OpenSearch's words for a field that the index does not have.
pub fn refused(ctx: &Context<'_>, field: &str) -> IndexError {
    shard_error(ctx, reason(field))
}

pub fn reason(field: &str) -> String {
    format!("No field mapping can be found for the field with name [{field}]")
}

/// Refuses `query` when it names a field that the index does not have and may not. The queries in it are checked when
/// they are compiled.
///
/// # Errors
///
/// [`refused`].
pub fn check_query(ctx: &Context<'_>, query: &Query) -> Result<(), IndexError> {
    if ctx.rules.allows_unmapped {
        return Ok(());
    }
    refuse(ctx, own(query, ctx.mappings))
}

/// Refuses `request`, with `aggs`, when what is not a query in it names a field that the index does not have and may
/// not.
///
/// # Errors
///
/// [`refused`].
pub fn check(
    ctx: &Context<'_>,
    request: &SearchRequest,
    aggs: Option<&[Agg]>,
) -> Result<(), IndexError> {
    if ctx.rules.allows_unmapped {
        return Ok(());
    }
    let sorts = request.sort.iter().map(|sort| sort.field.as_str());
    let collapse = request.collapse.iter().map(|collapse| &*collapse.field);
    let shown = request.fields.iter().map(|field| field.field.as_str());
    let shown = shown.filter(|field| !field.contains('*'));
    let mut named: Vec<&str> = sorts
        .filter(|field| !field.starts_with('_'))
        .chain(collapse)
        .chain(shown)
        .collect();
    for agg in aggs.unwrap_or_default() {
        of_agg(agg, &mut named);
    }
    let lacking = named
        .into_iter()
        .find(|field| !is_mapped(ctx.mappings, field));
    let marked = request
        .highlight
        .iter()
        .flat_map(|highlight| &highlight.fields);
    let mut marked = marked.filter_map(|field| field.query.as_deref());
    let lacking = lacking.map(str::to_owned);
    refuse(
        ctx,
        lacking.or_else(|| marked.find_map(|query| first(query, ctx.mappings))),
    )
}

fn of_agg<'a>(agg: &'a Agg, named: &mut Vec<&'a str>) {
    let sources = aliased::sources(agg).into_iter();
    named.extend(sources.filter_map(|source| source.field.as_deref()));
    for sub in &agg.subs {
        of_agg(sub, named);
    }
}

fn refuse(ctx: &Context<'_>, field: Option<String>) -> Result<(), IndexError> {
    field.map_or(Ok(()), |field| Err(refused(ctx, &field)))
}

/// The first field that `query`, or a query in it, names and `mappings` do not have.
pub fn first(query: &Query, mappings: &Mappings) -> Option<String> {
    own(query, mappings).or_else(|| {
        let parts = match query {
            Query::Nested(nested) => vec![&*nested.query],
            Query::ScriptScore(script) => vec![&script.query],
            Query::Ltr(ltr) => ltr.queries(),
            _ => parts(query),
        };
        parts.into_iter().find_map(|query| first(query, mappings))
    })
}

/// The queries that `query` combines.
pub fn parts(query: &Query) -> Vec<&Query> {
    match query {
        Query::Bool(bool) => [&bool.filter, &bool.must, &bool.must_not, &bool.should]
            .into_iter()
            .flatten()
            .collect(),
        Query::DisMax { queries, .. } => queries.iter().collect(),
        Query::ConstantScore { filter, .. } => vec![filter],
        Query::FunctionScore(query) => query.queries().collect(),
        Query::Boosting(query) => vec![&query.negative, &query.positive],
        _ => Vec::new(),
    }
}

/// The first field that `query` itself names and `mappings` do not have.
fn own(query: &Query, mappings: &Mappings) -> Option<String> {
    let named: Vec<&str> = match query {
        Query::Nested(_)
        | Query::Script(_)
        | Query::ScriptScore(_)
        | Query::Ltr(_)
        | Query::AllFields(_)
        | Query::Showing(_)
        | Query::Outside(_) => {
            return None;
        }
        Query::QueryString(query) => {
            let query = query_string::outline(mappings, query)?;
            return first(&query, mappings);
        }
        Query::Exists { field, .. } if fields::lookup(mappings, field).is_some() => return None,
        Query::MultiMatch(query) => query.fields.iter().map(|(field, _)| &**field).collect(),
        Query::CombinedFields(query) => query.fields.iter().map(|(field, _)| &**field).collect(),
        Query::MoreLikeThis(query) => query.fields.iter().flatten().map(String::as_str).collect(),
        Query::FunctionScore(query) => query.fields().collect(),
        _ if parts(query).is_empty() => candidates::reads(query).unwrap_or_default(),
        _ => return None,
    };
    let lacking = named
        .into_iter()
        .find(|field| !field.contains('*') && !is_mapped(mappings, field));
    lacking.map(str::to_owned)
}

/// Whether `mappings` have a field at `path` that is no object.
fn is_mapped(mappings: &Mappings, path: &str) -> bool {
    let is_object = |field: &FieldType| matches!(field, FieldType::Object(_));
    fields::is_metadata(path)
        || derived::is_one(mappings, path)
        || fields::lookup(mappings, path).is_some_and(|field| !is_object(field))
}
