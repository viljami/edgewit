//! A parsed [`Query`] made into a tantivy query for one shard, with the index's mappings (ADR 0008). Scores follow
//! OpenSearch 3: a keyword, number, date, `terms`, `range`, `exists` or `ids` match scores its boost (1 by default);
//! a boolean `term` scores BM25 as Lucene computes it; `bool` sums its scoring clauses.

use std::ops::Bound;

use serde_json::Value;
use tantivy::{
    Searcher, Term,
    query::{
        AllQuery, BooleanQuery, BoostQuery, ConstScoreQuery, EmptyQuery, Occur,
        Query as TantivyQuery, TermQuery, TermSetQuery,
    },
    schema::{Field, IndexRecordOption},
};

use super::{
    column::{ColumnQuery, Columns, Num, Test},
    query::{Bool, Query, Range},
};
use crate::{
    date_math,
    error::{ErrorKind, IndexError},
    fields::{self, Indexed},
    mapping::{FieldType, Mappings, Properties},
};

/// What a query needs to know about the shard it runs on.
pub struct Context<'a> {
    pub mappings: &'a Mappings,
    pub searcher: &'a Searcher,
    /// The `_id` and `_fields` fields.
    pub id: Field,
    pub fields: Field,
    /// Epoch milliseconds for `now` in date math.
    pub now: i64,
    pub index: &'a str,
    pub uuid: &'a str,
}

type Compiled = Box<dyn TantivyQuery>;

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
            let terms = values.iter().map(|id| Term::from_field_text(ctx.id, id));
            constant(Box::new(TermSetQuery::new(terms)), *boost)
        }
        Query::Bool(query) => boolean(ctx, query)?,
    })
}

fn constant(query: Compiled, score: f32) -> Compiled {
    Box::new(ConstScoreQuery::new(query, score))
}

fn column(path: &str, test: Test, boost: f32) -> Compiled {
    constant(
        Box::new(ColumnQuery {
            path: path.to_owned(),
            test,
        }),
        boost,
    )
}

fn keyword_term(ctx: &Context<'_>, path: &str, text: &str) -> Term {
    let mut term = Term::from_field_json_path(ctx.fields, path, true);
    term.append_type_and_str(text);
    term
}

/// OpenSearch's error for a query value its field cannot hold.
fn shard_error(ctx: &Context<'_>, reason: String) -> IndexError {
    IndexError {
        index: Some(ctx.index.to_owned()),
        index_uuid: Some(ctx.uuid.to_owned()),
        ..IndexError::of(ErrorKind::QueryShardException, reason)
    }
}

/// The text of a query value, as Java's `toString` gives it.
fn text(value: &Value) -> String {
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

fn term(ctx: &Context<'_>, path: &str, value: &Value, boost: f32) -> Result<Compiled, IndexError> {
    let Some(field) = fields::lookup(ctx.mappings, path) else {
        return Ok(Box::new(EmptyQuery));
    };
    Ok(match field {
        FieldType::Keyword => {
            let query = TermQuery::new(
                keyword_term(ctx, path, &text(value)),
                IndexRecordOption::Basic,
            );
            constant(Box::new(query), boost)
        }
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
        _ => column(path, Test::AnyOf(vec![number(ctx, field, value)?]), boost),
    })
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
    Ok(match field {
        FieldType::Keyword => {
            let terms = values
                .iter()
                .map(|value| keyword_term(ctx, path, &text(value)));
            constant(Box::new(TermSetQuery::new(terms)), boost)
        }
        FieldType::Boolean | FieldType::Date(_) => {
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
            column(path, Test::AnyOf(wanted), boost)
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
        FieldType::Object(_) | FieldType::Boolean => return Ok(Box::new(EmptyQuery)),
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
        Some(_) => leaves.push(path.to_owned()),
    }
    let clauses: Vec<(Occur, Compiled)> = leaves
        .into_iter()
        .map(|leaf| {
            let query: Compiled = Box::new(ColumnQuery {
                path: leaf,
                test: Test::Exists,
            });
            (Occur::Should, query)
        })
        .collect();
    constant(Box::new(BooleanQuery::new(clauses)), boost)
}

fn collect_leaves(properties: &Properties, path: &str, out: &mut Vec<String>) {
    for (name, field) in properties {
        let full = format!("{path}.{name}");
        match field {
            FieldType::Object(inner) => collect_leaves(inner, &full, out),
            _ => out.push(full),
        }
    }
}

fn boolean(ctx: &Context<'_>, query: &Bool) -> Result<Compiled, IndexError> {
    let mut clauses: Vec<(Occur, Compiled)> = Vec::new();
    for clause in &query.must {
        clauses.push((Occur::Must, compile(clause, ctx)?));
    }
    for clause in &query.filter {
        clauses.push((Occur::Must, constant(compile(clause, ctx)?, 0.0)));
    }
    for clause in &query.must_not {
        clauses.push((Occur::MustNot, compile(clause, ctx)?));
    }
    let required = !query.must.is_empty() || !query.filter.is_empty();
    let should = query.should.len();
    for clause in &query.should {
        clauses.push((Occur::Should, compile(clause, ctx)?));
    }
    let minimum = match &query.minimum_should_match {
        Some(spec) => minimum_should_match(spec, should),
        None if required => 0,
        None => usize::from(should > 0),
    };
    if !required && should == 0 {
        // Only `must_not`, or nothing: every other document matches, scoring 0 or (for `{}`) 1.
        let score = if query.must_not.is_empty() { 1.0 } else { 0.0 };
        clauses.push((Occur::Must, constant(Box::new(AllQuery), score)));
    }
    let compiled: Compiled = if minimum > 1 {
        let should_clauses: Vec<Compiled> = clauses
            .iter()
            .filter(|(occur, _)| *occur == Occur::Should)
            .map(|(_, query)| query.box_clone())
            .collect();
        let mut others: Vec<(Occur, Compiled)> = clauses
            .into_iter()
            .filter(|(occur, _)| *occur != Occur::Should)
            .collect();
        others.push((
            Occur::Must,
            Box::new(BooleanQuery::union_with_minimum_required_clauses(
                should_clauses,
                minimum,
            )),
        ));
        Box::new(BooleanQuery::new(others))
    } else if minimum == 1 && required {
        let should_clauses: Vec<Compiled> = clauses
            .iter()
            .filter(|(occur, _)| *occur == Occur::Should)
            .map(|(_, query)| query.box_clone())
            .collect();
        let mut others: Vec<(Occur, Compiled)> = clauses
            .into_iter()
            .filter(|(occur, _)| *occur != Occur::Should)
            .collect();
        others.push((Occur::Must, Box::new(BooleanQuery::union(should_clauses))));
        Box::new(BooleanQuery::new(others))
    } else {
        Box::new(BooleanQuery::new(clauses))
    };
    Ok(if (query.boost - 1.0).abs() > f32::EPSILON {
        Box::new(BoostQuery::new(compiled, query.boost))
    } else {
        compiled
    })
}

/// How many `should` clauses of `count` must match: a whole number, or a percentage, negative counting down from all.
fn minimum_should_match(spec: &str, count: usize) -> usize {
    let spec = spec.trim();
    let count_i = i64::try_from(count).unwrap_or(i64::MAX);
    let wanted = if let Some(percent) = spec.strip_suffix('%') {
        let percent: i64 = percent.trim().parse().unwrap_or(0);
        let part = count_i * percent.abs() / 100;
        if percent < 0 { count_i - part } else { part }
    } else {
        let n: i64 = spec.parse().unwrap_or(0);
        if n < 0 { count_i + n } else { n }
    };
    usize::try_from(wanted.clamp(0, count_i)).unwrap_or(0)
}

#[cfg(test)]
mod tests;
