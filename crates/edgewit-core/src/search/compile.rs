//! A parsed [`Query`] made into a tantivy query for one shard, with the index's mappings (ADR 0008). Scores follow
//! OpenSearch 3: a keyword, number, date, `terms`, `range`, `exists` or `ids` match scores its boost (1 by default);
//! a boolean `term` scores BM25 as Lucene computes it; `bool` sums its scoring clauses.

use std::ops::Bound;

use num_traits::AsPrimitive;
use serde_json::Value;
use tantivy::{
    Searcher, Term,
    fastfield::FastValue,
    query::{
        AllQuery, BooleanQuery, ConstScoreQuery, EmptyQuery, Occur, Query as TantivyQuery,
        TermQuery, TermSetQuery,
    },
    schema::IndexRecordOption,
};

use super::{
    column::{ColumnQuery, Columns, Num, Test},
    query::Query,
};
use crate::{
    aggs::{render::java_double, zone::Zone},
    date_math, decimal,
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    mapping::FieldType,
    moment::Unit,
    store::FIELDS,
    unsigned::{self, Unsigned},
};

pub(super) type Compiled = Box<dyn TantivyQuery>;

/// The tantivy query for `query` on this shard.
///
/// # Errors
///
/// OpenSearch's shard-level errors: `query_shard_exception` for a value its field cannot hold, `parse_exception`
/// for a date that does not parse.
pub fn compile(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
    match ctx.profile {
        Some(profile) => profile.compile(query, ctx),
        None => untimed(query, ctx),
    }
}

/// [`compile`] without a clock on `query` itself.
///
/// # Errors
///
/// Those of [`compile`].
pub fn untimed(query: &Query, ctx: &Context<'_>) -> Result<Compiled, IndexError> {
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
        Query::ConstantScore { filter, boost } => {
            constant(compile(filter, &ctx.unscored())?, *boost)
        }
        Query::AllFields(query) => compile(query, &ctx.all_fields())?,
        Query::DisMax {
            queries,
            tie_breaker,
            boost,
        } => super::dis_max::compile(ctx, queries, *tie_breaker, *boost)?,
        Query::MatchNone => Box::new(EmptyQuery),
        Query::Boosting(query) => super::boosting::compile(ctx, query)?,
        Query::FunctionScore(query) => super::function_score::compile(ctx, query)?,
        Query::Geo {
            field,
            shape,
            boost,
        } => match fields::lookup(ctx.mappings, field) {
            Some(FieldType::GeoPoint) => column(field, Test::Geo(shape.clone()), *boost),
            Some(FieldType::GeoShape(_)) => {
                constant(super::shape_query::meeting(field, shape), *boost)
            }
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
        Query::Shape(query) => super::shape_query::compile(ctx, query)?,
        Query::MultiMatch(query) => super::multi_match::compile(ctx, query)?,
        Query::Blended(query) => super::cross_fields::compile(ctx, query)?,
        Query::Places(query) => super::places::compile(ctx, query)?,
        Query::Spans(query) => super::spans::compile(ctx, query)?,
        Query::TermPattern(query) => super::term_pattern::compile(ctx, query)?,
        Query::Fuzzy(query) => super::fuzzy::compile(ctx, query)?,
        Query::Nested(query) => super::nested::compile(ctx, query)?,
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

/// The `_fields` term of a text at `path`.
#[must_use]
pub fn keyword_term(ctx: &Context<'_>, path: &str, text: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.schema.fields, path, true);
    term.append_type_and_str(text);
    term
}

/// The `_fields` term of a whole number at `path`. tantivy indexes every number of a JSON field in its inverted
/// index, an integral float as the same `i64` term, so a term's postings hold exactly the documents with a value
/// equal to `n`, as the column test `AnyOf` finds them.
#[must_use]
pub fn number_term<T: FastValue>(ctx: &Context<'_>, path: &str, n: T) -> Term {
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
            Num::Big(n) => Some(number_term(ctx, path, *n)),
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

/// A query value as the number that `field` indexes for it; `None` for a fraction in an `unsigned_long`, which holds none.
fn indexed_number(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
) -> Result<Option<Num>, IndexError> {
    if matches!(field, FieldType::UnsignedLong) {
        let read = unsigned_number(ctx, value)?;
        return Ok((!read.fraction).then_some(Num::of(read.whole)));
    }
    let number = number(ctx, field, value)?;
    Ok(Some(match (field, number) {
        (FieldType::HalfFloat, Num::Float(n)) => decimal::half(n.as_()).map_or(number, Num::Float),
        _ => number,
    }))
}

/// A query value on an `unsigned_long` field.
fn unsigned_number(ctx: &Context<'_>, value: &Value) -> Result<Unsigned, IndexError> {
    unsigned::of(value).map_err(|refusal| {
        let why = unsigned::reason(&text(value), refusal);
        shard_error(ctx, format!("failed to create query: {why}"))
    })
}

/// A query value as a number of `field`, but no `unsigned_long`: a whole one, or one with a fraction. That of a `half_float` still has the digits of
/// a `float`, which a range compares with.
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
        FieldType::ScaledFloat(factor) => parsed
            .as_f64()
            .map(|n| Num::Float(factor.round(n)))
            .ok_or_else(bad),
        FieldType::HalfFloat => {
            let single: f32 = parsed.as_f64().ok_or_else(bad)?.as_();
            if decimal::half(single).is_none() {
                return Err(shard_error(
                    ctx,
                    format!(
                        "failed to create query: [half_float] supports only finite values, but got [{}]",
                        java_double(single.into())
                    ),
                ));
            }
            Ok(Num::Float(single.into()))
        }
        _ => match parsed.as_i64() {
            Some(n) => Ok(Num::Int(n)),
            None => parsed.as_f64().map(Num::Float).ok_or_else(bad),
        },
    }
}

/// A query value as the column of the date field `field` holds it.
fn date(
    ctx: &Context<'_>,
    field: &FieldType,
    value: &Value,
    round_up: bool,
) -> Result<i64, IndexError> {
    let format = fields::date_format(field);
    dated(ctx, field, format, value, (round_up, &Zone::UTC)).map_err(|error| {
        // The root cause of a text that is no date is the parser's own error.
        if error.kind == ErrorKind::ParseException {
            error
        } else {
            shard_error(ctx, format!("failed to create query: {}", error.reason))
        }
    })
}

/// As [`date`], for a value in `format`; a partial date stands for its end when the first of the last is true, and is in
/// that zone.
fn dated(
    ctx: &Context<'_>,
    field: &FieldType,
    format: &str,
    value: &Value,
    (round_up, zone): (bool, &Zone),
) -> Result<i64, IndexError> {
    let moment = date_math::moment(&text(value), format, ctx.now, round_up, zone)?;
    Unit::of(field).unwrap_or(Unit::Millis).count(moment)
}

fn boolean_value(ctx: &Context<'_>, value: &Value) -> Result<bool, IndexError> {
    match fields::coerce(&FieldType::Boolean, value) {
        // An empty text is `false` in a document only.
        Some(Indexed::Bool(flag)) if value.as_str() != Some("") => Ok(flag),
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
    let Some(field) = searched(ctx, path)? else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Text(_) => super::text::term(ctx, path, &text(value), boost),
        FieldType::Keyword => {
            let text = ctx.mappings.normalize(path, text(value));
            let query = TermQuery::new(keyword_term(ctx, path, &text), IndexRecordOption::Basic);
            constant(Box::new(query), boost)
        }
        FieldType::Ip => ip_term(ctx, path, value, boost)?,
        FieldType::GeoPoint | FieldType::GeoShape(_) => return Err(exact_geo(ctx, path)),
        FieldType::Binary(_) => return Err(not_searched(ctx)),
        FieldType::Completion(_) => completion::lines(ctx, path, &[text(value)], boost),
        FieldType::Boolean => {
            let flag = boolean_value(ctx, value)?;
            let score = if ctx.mappings.is_indexed(path) {
                bm25(ctx, path, flag)
            } else {
                1.0
            };
            column(path, Test::Bool(flag), score * boost)
        }
        FieldType::Date(_) | FieldType::DateNanos(_) => {
            let lower = date(ctx, field, value, false)?;
            let upper = date(ctx, field, value, true)?;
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
        _ => {
            let wanted = indexed_number(ctx, field, value)?;
            numbers_equal(ctx, path, wanted.into_iter().collect(), boost)
        }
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

/// OpenSearch's error for a term on a `binary` field.
fn not_searched(ctx: &Context<'_>) -> IndexError {
    shard_error(ctx, "Binary fields do not support searching".to_owned())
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
    let segments = ctx.weighed_by().iter().flat_map(Searcher::segment_readers);
    for reader in segments {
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
    super::limits::check_terms(ctx, values.len())?;
    if values.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    let Some(field) = searched(ctx, path)? else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Keyword => {
            let terms = values
                .iter()
                .map(|value| ctx.mappings.normalize(path, text(value)))
                .map(|text| keyword_term(ctx, path, &text));
            constant(Box::new(TermSetQuery::new(terms)), boost)
        }
        FieldType::Text(_) => {
            let terms = values.iter().map(|value| {
                let mut term = Term::from_field_json_path(ctx.schema.text, path, true);
                term.append_type_and_str(&text(value));
                term
            });
            constant(Box::new(TermSetQuery::new(terms)), boost)
        }
        FieldType::GeoPoint | FieldType::GeoShape(_) => return Err(exact_geo(ctx, path)),
        FieldType::Binary(_) => return Err(not_searched(ctx)),
        FieldType::Completion(_) => {
            let lines: Vec<String> = values.iter().map(text).collect();
            completion::lines(ctx, path, &lines, boost)
        }
        FieldType::Boolean | FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::Ip => {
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
                .filter_map(|value| indexed_number(ctx, field, value).transpose())
                .collect::<Result<Vec<_>, _>>()?;
            numbers_equal(ctx, path, wanted, boost)
        }
    })
}

pub mod access;
pub mod completion;
mod context;
mod exists;
mod range;

use access::searched;
pub use context::Context;
use exists::exists;
use range::range;

#[cfg(test)]
mod tests;
