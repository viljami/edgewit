//! A parsed [`Query`] made into a tantivy query for one shard, with the index's mappings (ADR 0008). Scores follow
//! OpenSearch 3: a keyword, number, date, `terms`, `range`, `exists` or `ids` match scores its boost (1 by default);
//! a boolean `term` scores BM25 as Lucene computes it; `bool` sums its scoring clauses.

use std::ops::Bound;

use serde_json::Value;
use tantivy::{
    Searcher, Term,
    query::{
        AllQuery, BooleanQuery, ConstScoreQuery, EmptyQuery, Occur, Query as TantivyQuery,
        TermQuery, TermSetQuery,
    },
    schema::IndexRecordOption,
};

use super::{
    column::{ColumnQuery, Columns, Num, Test},
    query::{Query, Range},
};
use crate::{
    date_math,
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    mapping::{FieldType, Mappings, Properties},
    settings::Limits,
    store::{FIELDS, NORMS, SchemaFields},
};

/// What a query needs to know about the shard it runs on.
pub struct Context<'a> {
    pub mappings: &'a Mappings,
    pub searcher: &'a Searcher,
    pub schema: SchemaFields,
    /// Epoch milliseconds for `now` in date math.
    pub now: i64,
    pub index: &'a str,
    pub uuid: &'a str,
    /// The index's limits on a query's size.
    pub limits: &'a Limits,
    /// With `dfs_query_then_fetch` (ADR 0019): every shard the search runs on, whose term and collection statistics
    /// score text together. Empty: this shard's own statistics, as `query_then_fetch` scores.
    pub peers: &'a [Searcher],
}

pub(super) type Compiled = Box<dyn TantivyQuery>;

/// The tantivy query for `query` on this shard.
///
/// # Errors
///
/// OpenSearch's shard-level errors: `query_shard_exception` for a value its field cannot hold, `parse_exception`
/// for a date that does not parse.
pub fn compile(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    Ok(match query {
        Query::MatchAll { boost } => constant(Box::new(AllQuery), *boost),
        Query::Term {
            field,
            value,
            boost,
        } => term(ctx, field, value, *boost)?,
        Query::Terms {
            field,
            values,
            boost,
        } => terms(ctx, field, values, *boost)?,
        Query::Range(range) => self::range(ctx, range)?,
        Query::Exists { field, boost } => exists(ctx, field, *boost),
        Query::Ids { values, boost } => {
            let terms = values
                .iter()
                .map(|id| Term::from_field_text(ctx.schema.id, id));
            constant(Box::new(TermSetQuery::new(terms)), *boost)
        }
        Query::Bool(query) => super::boolean::boolean(ctx, query)?,
        Query::Match(query) => super::text::match_query(ctx, query)?,
        Query::MatchPhrase(query) => super::text::match_phrase(ctx, query)?,
        Query::PhrasePrefix(query) => super::phrase_prefix::compile(ctx, query)?,
        Query::ConstantScore { filter, boost } => constant(compile(filter, ctx)?, *boost),
        Query::DisMax {
            queries,
            tie_breaker,
        } => super::dis_max::compile(ctx, queries, *tie_breaker)?,
        Query::Geo {
            field,
            shape,
            boost,
        } => match fields::lookup(ctx.mappings, field) {
            Some(FieldType::GeoPoint) => column(field, Test::Geo(*shape), *boost),
            None => Box::new(EmptyQuery),
            Some(other) => {
                return Err(shard_error(
                    ctx,
                    format!(
                        "field [{field}] is not a geo_point field, but of type [{}]",
                        other.name()
                    ),
                ));
            }
        },
        Query::MultiMatch(query) => super::multi_match::compile(ctx, query)?,
        Query::TermPattern(query) => super::term_pattern::compile(ctx, query)?,
        Query::Fuzzy(query) => super::fuzzy::compile(ctx, query)?,
        Query::QueryString(query) => compile(&super::query_string::expand(ctx, query)?, ctx)?,
    })
}

fn constant(query: Compiled, score: f32) -> Compiled {
    Box::new(ConstScoreQuery::new(query, score))
}

fn column(path: &str, test: Test, boost: f32) -> Compiled {
    constant(
        Box::new(ColumnQuery {
            root: FIELDS,
            path: path.to_owned(),
            test,
        }),
        boost,
    )
}

fn keyword_term(ctx: &Context<'_>, path: &str, text: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.fields, path, true);
    term.append_type_and_str(text);
    term
}

/// The `_fields` term of a whole number at `path`. tantivy indexes every number of a JSON field in its inverted
/// index, an integral float as the same `i64` term, so a term's postings hold exactly the documents with a value
/// equal to `n`, as the column test `AnyOf` finds them.
fn number_term(ctx: &Context<'_>, path: &str, n: i64) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.fields, path, true);
    term.append_type_and_fast_value(n);
    term
}

/// Documents with a number equal to one of `wanted`: through the postings of their terms when all are whole numbers,
/// which a conjunction can lead with and skip through; otherwise by testing the column.
fn numbers_equal(ctx: &Context<'_>, path: &str, wanted: Vec<Num>, boost: f32) -> Compiled {
    let whole: Option<Vec<Term>> = wanted
        .iter()
        .map(|n| match n {
            Num::Int(n) => Some(number_term(ctx, path, *n)),
            Num::Float(_) => None,
        })
        .collect();
    match whole.as_deref() {
        Some([term]) => constant(
            Box::new(TermQuery::new(term.clone(), IndexRecordOption::Basic)),
            boost,
        ),
        Some(terms) if !terms.is_empty() => {
            constant(Box::new(TermSetQuery::new(terms.to_vec())), boost)
        }
        _ => column(path, Test::AnyOf(wanted), boost),
    }
}

/// OpenSearch's error for a query value its field cannot hold.
pub(super) fn shard_error(ctx: &Context<'_>, reason: String) -> IndexError {
    IndexError {
        index: Some(ctx.index.to_owned()),
        index_uuid: Some(ctx.uuid.to_owned()),
        ..IndexError::of(ErrorKind::QueryShardException, reason)
    }
}

/// The text of a query value, as Java's `toString` gives it.
pub(super) fn text(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    }
}

/// A query value as a number of `field` (integer types, `double`, `float`).
fn number(ctx: &Context<'_>, field: &FieldType, value: &Value) -> Result<Num, IndexError> {
    let parsed = match value {
        Value::Number(number) => Some(number.clone()),
        Value::String(text) => serde_json::from_str::<serde_json::Number>(text.trim()).ok(),
        _ => None,
    };
    let bad = || {
        shard_error(
            ctx,
            format!(
                "failed to create query: For input string: \"{}\"",
                text(value)
            ),
        )
    };
    let parsed = parsed.ok_or_else(bad)?;
    match field {
        FieldType::Double => parsed.as_f64().map(Num::Float).ok_or_else(bad),
        FieldType::Float => match fields::coerce(field, &Value::Number(parsed)) {
            Some(Indexed::Double(n)) => Ok(Num::Float(n)),
            _ => Err(bad()),
        },
        _ => match parsed.as_i64() {
            Some(n) => Ok(Num::Int(n)),
            None => parsed.as_f64().map(Num::Float).ok_or_else(bad),
        },
    }
}

/// A query value as epoch milliseconds of a date field (`format` overrides the field's own).
fn date(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
    format: Option<&str>,
    round_up: bool,
) -> Result<i64, IndexError> {
    let format = format.unwrap_or_else(|| fields::date_format(field));
    date_math::resolve(&text(value), format, ctx.now, round_up)
}

fn boolean_value(ctx: &Context<'_>, value: &Value) -> Result<bool, IndexError> {
    match fields::coerce(&FieldType::Boolean, value) {
        Some(Indexed::Bool(flag)) => Ok(flag),
        _ => Err(shard_error(
            ctx,
            format!(
                "failed to create query: Can't parse boolean value [{}], expected [true] or [false]",
                text(value)
            ),
        )),
    }
}

pub(super) fn term(
    ctx: &Context<'_>,
    path: &str,
    value: &Value,
    boost: f32,
) -> Result<Compiled, IndexError> {
    let Some(field) = fields::lookup(ctx.mappings, path) else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Text(_) => super::text::term(ctx, path, &text(value), boost),
        FieldType::Keyword => {
            let query = TermQuery::new(
                keyword_term(ctx, path, &text(value)),
                IndexRecordOption::Basic,
            );
            constant(Box::new(query), boost)
        }
        FieldType::Ip => ip_term(ctx, path, value, boost)?,
        FieldType::GeoPoint => return Err(exact_geo(ctx, path)),
        FieldType::Boolean => {
            let flag = boolean_value(ctx, value)?;
            let score = bm25(ctx, path, flag) * boost;
            column(path, Test::Bool(flag), score)
        }
        FieldType::Date(_) => {
            let lower = date(ctx, field, value, None, false)?;
            let upper = date(ctx, field, value, None, true)?;
            column(
                path,
                Test::Between(
                    Bound::Included(Num::Int(lower)),
                    Bound::Included(Num::Int(upper)),
                ),
                boost,
            )
        }
        FieldType::Object(_) => Box::new(EmptyQuery),
        _ => numbers_equal(ctx, path, vec![number(ctx, field, value)?], boost),
    })
}

/// A term on an `ip` field: one address, or every address of a CIDR block.
fn ip_term(
    ctx: &Context<'_>,
    path: &str,
    value: &Value,
    boost: f32,
) -> Result<Compiled, IndexError> {
    let written = text(value);
    if let Some((first, last)) = crate::ip::cidr(&written) {
        let test = Test::Text(Bound::Included(first), Bound::Included(last));
        return Ok(column(path, test, boost));
    }
    let indexed = crate::ip::encode(&written).ok_or_else(|| not_an_ip(ctx, value))?;
    let query = TermQuery::new(keyword_term(ctx, path, &indexed), IndexRecordOption::Basic);
    Ok(constant(Box::new(query), boost))
}

/// OpenSearch's error for a term on a `geo_point` field.
fn exact_geo(ctx: &Context<'_>, path: &str) -> IndexError {
    shard_error(
        ctx,
        format!(
            "Geometry fields do not support exact searching, use dedicated geometry queries instead: [{path}]"
        ),
    )
}

/// OpenSearch's error for a query value that is no address.
fn not_an_ip(ctx: &Context<'_>, value: &Value) -> IndexError {
    shard_error(
        ctx,
        format!(
            "failed to create query: '{}' is not an IP string literal.",
            text(value)
        ),
    )
}

/// Lucene's BM25 score of a one-term boolean match: no norms, so the length factor is 1.
fn bm25(ctx: &Context<'_>, path: &str, flag: bool) -> f32 {
    let (mut with_value, mut with_field) = (0_u64, 0_u64);
    for reader in ctx.searcher.segment_readers() {
        let Ok(columns) = Columns::open(reader, path) else {
            continue;
        };
        for doc in 0..reader.max_doc() {
            let mut values = columns.bools(doc).peekable();
            if values.peek().is_some() {
                with_field += 1;
            }
            if values.any(|value| value == flag) {
                with_value += 1;
            }
        }
    }
    let (df, dc) = (with_value.to_string(), with_field.to_string());
    let (df, dc): (f64, f64) = (df.parse().unwrap_or(0.0), dc.parse().unwrap_or(0.0));
    let idf: f32 = (1.0 + (dc - df + 0.5) / (df + 0.5))
        .ln()
        .to_string()
        .parse()
        .unwrap_or(0.0);
    let norm_inverse = 1.0_f32 / 1.2_f32;
    idf - idf / (1.0 + norm_inverse)
}

fn terms(
    ctx: &Context<'_>,
    path: &str,
    values: &[Value],
    boost: f32,
) -> Result<Compiled, IndexError> {
    let Some(field) = fields::lookup(ctx.mappings, path) else {
        return Ok(Box::new(EmptyQuery));
    };
    super::limits::check_terms(ctx, values.len())?;
    Ok(match field {
        FieldType::Keyword => {
            let terms = values
                .iter()
                .map(|value| keyword_term(ctx, path, &text(value)));
            constant(Box::new(TermSetQuery::new(terms)), boost)
        }
        FieldType::GeoPoint => return Err(exact_geo(ctx, path)),
        FieldType::Boolean | FieldType::Date(_) | FieldType::Ip => {
            let clauses = values
                .iter()
                .map(|value| Ok((Occur::Should, term(ctx, path, value, 1.0)?)))
                .collect::<Result<Vec<_>, IndexError>>()?;
            constant(Box::new(BooleanQuery::new(clauses)), boost)
        }
        FieldType::Object(_) => Box::new(EmptyQuery),
        _ => {
            let wanted = values
                .iter()
                .map(|value| number(ctx, field, value))
                .collect::<Result<Vec<_>, _>>()?;
            numbers_equal(ctx, path, wanted, boost)
        }
    })
}

fn range(ctx: &Context<'_>, range: &Range) -> Result<Compiled, IndexError> {
    let Some(field) = fields::lookup(ctx.mappings, &range.field) else {
        return Ok(Box::new(EmptyQuery));
    };
    let (lower, upper) = match field {
        FieldType::Keyword => {
            let bound =
                |included: &Option<Value>, excluded: &Option<Value>| match (included, excluded) {
                    (_, Some(value)) => Bound::Excluded(text(value)),
                    (Some(value), None) => Bound::Included(text(value)),
                    (None, None) => Bound::Unbounded,
                };
            let test = Test::Text(bound(&range.gte, &range.gt), bound(&range.lte, &range.lt));
            return Ok(column(&range.field, test, range.boost));
        }
        FieldType::Ip => {
            let bound = |value: &Value, excluded: bool| {
                let indexed =
                    crate::ip::encode(&text(value)).ok_or_else(|| not_an_ip(ctx, value))?;
                Ok::<_, IndexError>(if excluded {
                    Bound::Excluded(indexed)
                } else {
                    Bound::Included(indexed)
                })
            };
            let side =
                |included: &Option<Value>, excluded: &Option<Value>| match (included, excluded) {
                    (_, Some(value)) => bound(value, true),
                    (Some(value), None) => bound(value, false),
                    (None, None) => Ok(Bound::Unbounded),
                };
            let test = Test::Text(side(&range.gte, &range.gt)?, side(&range.lte, &range.lt)?);
            return Ok(column(&range.field, test, range.boost));
        }
        FieldType::Object(_) | FieldType::Boolean => return Ok(Box::new(EmptyQuery)),
        FieldType::GeoPoint => {
            return Err(shard_error(
                ctx,
                format!(
                    "failed to create query: Field [{}] of type [geo_point] does not support range queries",
                    range.field
                ),
            ));
        }
        FieldType::Date(_) => {
            let format = range.format.as_deref();
            let at =
                |value: &Value, round_up| date(ctx, field, value, format, round_up).map(Num::Int);
            let lower = match (&range.gt, &range.gte) {
                (Some(value), _) => Bound::Excluded(at(value, true)?),
                (None, Some(value)) => Bound::Included(at(value, false)?),
                (None, None) => Bound::Unbounded,
            };
            let upper = match (&range.lt, &range.lte) {
                (Some(value), _) => Bound::Excluded(at(value, false)?),
                (None, Some(value)) => Bound::Included(at(value, true)?),
                (None, None) => Bound::Unbounded,
            };
            (lower, upper)
        }
        _ => {
            let at = |value: &Value| number(ctx, field, value);
            let lower = match (&range.gt, &range.gte) {
                (Some(value), _) => Bound::Excluded(at(value)?),
                (None, Some(value)) => Bound::Included(at(value)?),
                (None, None) => Bound::Unbounded,
            };
            let upper = match (&range.lt, &range.lte) {
                (Some(value), _) => Bound::Excluded(at(value)?),
                (None, Some(value)) => Bound::Included(at(value)?),
                (None, None) => Bound::Unbounded,
            };
            (lower, upper)
        }
    };
    Ok(column(
        &range.field,
        Test::Between(lower, upper),
        range.boost,
    ))
}

fn exists(ctx: &Context<'_>, path: &str, boost: f32) -> Compiled {
    let mut leaves = Vec::new();
    match fields::lookup(ctx.mappings, path) {
        None => return Box::new(EmptyQuery),
        Some(FieldType::Object(properties)) => collect_leaves(properties, path, &mut leaves),
        Some(field) => leaves.push((path.to_owned(), column_root(field))),
    }
    let clauses: Vec<(Occur, Compiled)> = leaves
        .into_iter()
        .map(|(leaf, root)| {
            let query: Compiled = Box::new(ColumnQuery {
                root,
                path: leaf,
                test: Test::Exists,
            });
            (Occur::Should, query)
        })
        .collect();
    constant(Box::new(BooleanQuery::new(clauses)), boost)
}

fn collect_leaves(properties: &Properties, path: &str, out: &mut Vec<(String, &'static str)>) {
    for (name, field) in properties {
        let full = format!("{path}.{name}");
        match field {
            FieldType::Object(inner) => collect_leaves(inner, &full, out),
            _ => out.push((full, column_root(field))),
        }
    }
}

/// The JSON field whose columns show that a field has a value: `_norms` for `text`, `_fields` for the rest.
fn column_root(field: &FieldType) -> &'static str {
    if matches!(field, FieldType::Text(_)) {
        NORMS
    } else {
        FIELDS
    }
}

#[cfg(test)]
mod tests;
