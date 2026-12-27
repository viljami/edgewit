//! The condition of a `WHERE` (ADR 0238): what an index can answer becomes a query, and what is left is computed on
//! each hit. The parts that `AND` joins are told apart one by one.

use serde_json::{Value, json};

use super::{
    SqlError, dsl,
    expression::{Context, Dialect, Expr, Join, bind, full_text::FullText, stamp},
    kind::Kind,
    parser::Op,
    rows::{self, Computed},
};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    search::compile::is_in_range,
};

/// A condition, ready to search with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Filter {
    /// What the hits must match.
    pub query: Value,
    /// What each hit must meet besides, computed on its fields.
    pub rest: Vec<Computed>,
}

/// The condition `filter` on an index with `mappings`, constants such as `now()` as `context` has them.
///
/// # Errors
///
/// A field the index does not have, and a function or an operator given what it does not take.
pub fn filter(
    filter: Option<&Expr>,
    mappings: &Mappings,
    context: &Context,
) -> Result<Filter, SqlError> {
    let scores = context.dialect == Dialect::Ppl && filter.is_some_and(Expr::searches);
    let pusher = Pusher {
        mappings,
        context,
        scores,
    };
    let mut queries = Vec::new();
    let mut rest = Vec::new();
    let mut told: Vec<&FullText> = Vec::new();
    for part in filter
        .map(|filter| parts(filter, Join::And))
        .into_iter()
        .flatten()
    {
        if let Some(query) = pusher.query(part)? {
            queries.push(query);
        } else {
            part.full_texts(&mut told);
            rest.push(Computed::condition(
                &asked(part),
                mappings,
                context.dialect,
            )?);
        }
    }
    let query = match queries.len() {
        0 => json!({"match_all": {}}),
        1 => queries.remove(0),
        _ => pusher.all(&queries),
    };
    let query = telling(query, &told, if scores { "must" } else { "filter" })?;
    Ok(Filter { query, rest })
}

/// `query`, the clause `kept`, with each hit telling which of `calls` find it.
pub(super) fn telling(query: Value, calls: &[&FullText], kept: &str) -> Result<Value, SqlError> {
    if calls.is_empty() {
        return Ok(query);
    }
    let told = calls
        .iter()
        .map(|call| Ok(json!({"bool": {"must": [call.query()?], "_name": name(call)}})))
        .collect::<Result<Vec<_>, SqlError>>()?;
    Ok(json!({"bool": {kept: [query], "should": told}}))
}

/// The name that a hit tells of `call` by.
fn name(call: &FullText) -> String {
    format!("{}{call}", rows::MATCHED)
}

/// `expr`, which is computed on each hit, with every full-text function in it asked of what the hit tells.
pub(super) fn asked(expr: &Expr) -> Expr {
    expr.replaced(&|part| {
        let Expr::FullText(call) = part else {
            return None;
        };
        // A hit tells only of what finds it.
        let is_missing = Expr::IsNull(Box::new(Expr::Field(name(call))));
        Some(Expr::Not(Box::new(is_missing)))
    })
}

/// What `join` joins in `expr`, in order: a chain parses as a pair in a pair, one for each operator.
pub(crate) fn parts(expr: &Expr, join: Join) -> Vec<&Expr> {
    let mut found = Vec::new();
    let mut rest = expr;
    while let Expr::Join(joined, left, right) = rest
        && *joined == join
    {
        found.push(&**right);
        rest = left;
    }
    found.push(rest);
    found.reverse();
    found
}

/// A value that a field is compared with.
#[derive(Debug, Clone, PartialEq)]
enum Constant {
    /// As a query takes it: a number, a boolean or a text, which a date field reads by its format.
    Plain(Value),
    /// A date and time that was computed, in ISO 8601.
    Instant(String),
}

struct Pusher<'a> {
    mappings: &'a Mappings,
    context: &'a Context,
    /// Whether the hits come by their scores: PPL orders by those of its full-text functions.
    scores: bool,
}

/// The most dates of an `IN` that are a query, each a range of its own. A query takes only so many clauses.
const MOST_DATES: usize = 500;

impl Pusher<'_> {
    /// The query for the documents that meet `expr`, or `None` where the index cannot tell.
    /// Where scores count, a part without a full-text function gives 1, as in OpenSearch.
    fn query(&self, expr: &Expr) -> Result<Option<Value>, SqlError> {
        let query = self.unscored(expr)?;
        let is_plain = self.scores && !expr.searches();
        Ok(query.map(|query| {
            if is_plain {
                json!({"constant_score": {"filter": query}})
            } else {
                query
            }
        }))
    }

    fn unscored(&self, expr: &Expr) -> Result<Option<Value>, SqlError> {
        match expr {
            Expr::Join(join @ (Join::And | Join::Or), ..) => self.joined(expr, *join),
            Expr::Not(inner) => self.negated(inner),
            Expr::Field(name) if self.is_flag(name) => Ok(Some(
                json!({"term": {dsl::exact(name, self.mappings)?: true}}),
            )),
            Expr::IsNull(_) | Expr::Call(..) => match null_test(expr) {
                Some((name, true)) => self.exists(name).map(not).map(Some),
                Some((name, false)) => self.exists(name).map(Some),
                None => Ok(None),
            },
            Expr::Compare(op, left, right) => match (&**left, &**right) {
                (Expr::Field(name), value) if !matches!(value, Expr::Field(_)) => {
                    self.compared(name, *op, value)
                }
                (value, Expr::Field(name)) => self.compared(name, op.flipped(), value),
                _ => Ok(None),
            },
            Expr::In(value, list) => {
                let Expr::Field(name) = &**value else {
                    return Ok(None);
                };
                if self.is_date(name) {
                    if list.len() > MOST_DATES {
                        return Ok(None);
                    }
                    let equal = |to| self.compared(name, Op::Eq, to);
                    let any = list
                        .iter()
                        .map(equal)
                        .collect::<Result<Option<Vec<_>>, _>>()?;
                    return Ok(any.map(either));
                }
                let Some(field) = self.compared_field(name)? else {
                    return Ok(None);
                };
                let values = list
                    .iter()
                    .map(|value| self.bound(name, value))
                    .collect::<Result<Option<Vec<_>>, _>>()?;
                Ok(values
                    .and_then(|values| values.into_iter().map(Constant::plain).collect())
                    .map(|values: Vec<Value>| json!({"terms": {field: values}})))
            }
            Expr::Between(value, low, high) => {
                let Expr::Field(name) = &**value else {
                    return Ok(None);
                };
                let (Some(low), Some(high)) = (self.bound(name, low)?, self.bound(name, high)?)
                else {
                    return Ok(None);
                };
                self.range(name, vec![("gte", low), ("lte", high)])
            }
            Expr::Like(value, pattern) => match (&**value, &**pattern) {
                (Expr::Field(name), Expr::Literal(Value::String(pattern))) => {
                    let field = dsl::exact(name, self.mappings)?;
                    if self.is_analyzed(&field) {
                        return Ok(None);
                    }
                    let pattern = dsl::wildcard(pattern);
                    Ok(Some(
                        json!({"wildcard": {field: {"value": pattern, "case_insensitive": true}}}),
                    ))
                }
                _ => Ok(None),
            },
            Expr::FullText(call) => {
                if let Some(Expr::Field(name)) = &call.field {
                    dsl::known(name, self.mappings)?;
                }
                call.query().map(Some)
            }
            _ => Ok(None),
        }
    }

    /// The query of all of `queries`.
    fn all(&self, queries: &[Value]) -> Value {
        let clause = if self.scores { "must" } else { "filter" };
        json!({"bool": {clause: queries}})
    }

    /// The query of a chain of `AND`s or of `OR`s as the clauses of one `bool`: one for each operator would nest the
    /// query past the depth a search body may have.
    fn joined(&self, expr: &Expr, join: Join) -> Result<Option<Value>, SqlError> {
        let queries = parts(expr, join)
            .into_iter()
            .map(|part| self.query(part))
            .collect::<Result<Option<Vec<_>>, _>>()?;
        Ok(queries.map(|queries| match join {
            Join::And => self.all(&queries),
            _ => either(queries),
        }))
    }

    /// The query of `NOT expr`. In SQL it holds wherever `expr` does not. In PPL `NOT NULL` is `NULL`, so a document
    /// without the field meets neither.
    fn negated(&self, expr: &Expr) -> Result<Option<Value>, SqlError> {
        if self.context.dialect == Dialect::Sql {
            return Ok(self.query(expr)?.map(not));
        }
        let negated = |expr: &Expr| Box::new(Expr::Not(Box::new(expr.clone())));
        match expr {
            Expr::Not(inner) => self.query(inner),
            Expr::Join(Join::And, left, right) => {
                self.query(&Expr::Join(Join::Or, negated(left), negated(right)))
            }
            Expr::Join(Join::Or, left, right) => {
                self.query(&Expr::Join(Join::And, negated(left), negated(right)))
            }
            _ if null_test(expr).is_some() || expr.searches() => Ok(self.query(expr)?.map(not)),
            _ => {
                let Some(query) = self.query(expr)? else {
                    return Ok(None);
                };
                let mut names = Vec::new();
                expr.fields(&mut names);
                names.dedup();
                let known = names
                    .iter()
                    .map(|name| self.exists(name))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(Some(
                    json!({"bool": {"filter": known, "must_not": [query]}}),
                ))
            }
        }
    }

    fn is_flag(&self, name: &str) -> bool {
        matches!(
            fields::lookup(self.mappings, name),
            Some(FieldType::Boolean)
        )
    }

    fn is_date(&self, name: &str) -> bool {
        matches!(
            fields::lookup(self.mappings, name),
            Some(FieldType::Date(_) | FieldType::DateNanos(_))
        )
    }

    fn is_analyzed(&self, name: &str) -> bool {
        matches!(
            fields::lookup(self.mappings, name),
            Some(FieldType::Text(_))
        )
    }

    /// The field that has the values of `name` to compare as a whole. `None` for a text that only has its words: SQL
    /// compares with those, and PPL with the text.
    fn compared_field(&self, name: &str) -> Result<Option<String>, SqlError> {
        let field = dsl::exact(name, self.mappings)?;
        let only_words = self.context.dialect == Dialect::Ppl && self.is_analyzed(&field);
        Ok((!only_words).then_some(field))
    }

    fn exists(&self, name: &str) -> Result<Value, SqlError> {
        dsl::known(name, self.mappings)?;
        Ok(json!({"exists": {"field": name}}))
    }

    fn compared(&self, name: &str, op: Op, value: &Expr) -> Result<Option<Value>, SqlError> {
        if name == rows::SCORE {
            return Ok(None);
        }
        dsl::known(name, self.mappings)?;
        let Some(value) = self.bound(name, value)? else {
            return Ok(None);
        };
        let bound = match op {
            Op::Eq | Op::Ne => {
                let Some(field) = self.compared_field(name)? else {
                    return Ok(None);
                };
                let term = match value {
                    Constant::Plain(value) => json!({"term": {&field: value}}),
                    // Only a range takes a point in time whatever the format of the field.
                    Constant::Instant(_) => {
                        let bounds = vec![("gte", value.clone()), ("lte", value)];
                        let Some(range) = self.range(name, bounds)? else {
                            return Ok(None);
                        };
                        range
                    }
                };
                // Rows without the field are no answer to `!=`, as SQL's NULL compares to nothing.
                return Ok(Some(if op == Op::Eq {
                    term
                } else {
                    json!({"bool": {"filter": [{"exists": {"field": field}}], "must_not": [term]}})
                }));
            }
            Op::Lt => "lt",
            Op::Le => "lte",
            Op::Gt => "gt",
            Op::Ge => "gte",
        };
        self.range(name, vec![(bound, value)])
    }

    /// The values of the field `name` within `bounds`, or `None` where they are of kinds that do not go together.
    fn range(&self, name: &str, bounds: Vec<(&str, Constant)>) -> Result<Option<Value>, SqlError> {
        let field = dsl::exact(name, self.mappings)?;
        let instants = bounds
            .iter()
            .filter(|(_, bound)| matches!(bound, Constant::Instant(_)))
            .count();
        if instants > 0 && (instants < bounds.len() || !self.is_date(name)) {
            return Ok(None);
        }
        let mut range = json!({});
        for (bound, value) in bounds {
            range[bound] = match value {
                Constant::Plain(value) => value,
                Constant::Instant(text) => text.into(),
            };
        }
        if instants > 0 {
            range["format"] = "strict_date_optional_time_nanos".into();
        }
        Ok(Some(json!({"range": {field: range}})))
    }

    /// The value to compare the field `name` with. A date field compares with the instant that a text writes: a day is
    /// its midnight. `None` for a number out of the range of the field. Any other text is for the format of the field to read.
    fn bound(&self, name: &str, expr: &Expr) -> Result<Option<Constant>, SqlError> {
        let value = self.constant(expr)?;
        if self.is_date(name)
            && let Some(Constant::Plain(Value::String(text))) = &value
            && let Ok(instant) = stamp(text)
        {
            return Ok(Some(Constant::Instant(instant.to_string())));
        }
        if let Some(Constant::Plain(value)) = &value
            && let (Some(number), Some(field)) =
                (value.as_f64(), fields::lookup(self.mappings, name))
            && !is_in_range(field, number)
        {
            // A query refuses the number, which each row can still be compared with.
            return Ok(None);
        }
        Ok(value)
    }

    /// The value of an expression that reads no field; `None` for one that does, for `NULL` and for a time of day.
    fn constant(&self, expr: &Expr) -> Result<Option<Constant>, SqlError> {
        if let Expr::Literal(value) = expr {
            return Ok((!value.is_null()).then(|| Constant::Plain(value.clone())));
        }
        let mut names = Vec::new();
        expr.fields(&mut names);
        if !names.is_empty() {
            return Ok(None);
        }
        let dialect = self.context.dialect;
        let bound = bind(expr, dialect, &|name| Err(SqlError::unknown_field(name)))?;
        let value = bound.evaluate(self.context, &|_| Value::Null)?;
        Ok(match (&bound.kind, value) {
            (_, Value::Null) | (Kind::Time | Kind::Interval, _) => None,
            (Kind::Date, Value::String(date)) => Some(Constant::Instant(date)),
            (kind, Value::String(stamp)) if kind.is_temporal() => {
                Some(Constant::Instant(stamp.replacen(' ', "T", 1)))
            }
            (_, value) => Some(Constant::Plain(value)),
        })
    }
}

impl Constant {
    fn plain(self) -> Option<Value> {
        match self {
            Self::Plain(value) => Some(value),
            Self::Instant(_) => None,
        }
    }
}

/// The field that `expr` tests for `NULL`, and whether it is to be `NULL`: `f IS NULL`, `isnull(f)`, `isnotnull(f)`.
fn null_test(expr: &Expr) -> Option<(&str, bool)> {
    let (field, is_null) = match expr {
        Expr::IsNull(inner) => (&**inner, true),
        Expr::Call(name, arguments) => match (name.as_str(), arguments.as_slice()) {
            ("isnull", [field]) => (field, true),
            ("isnotnull", [field]) => (field, false),
            _ => return None,
        },
        _ => return None,
    };
    match field {
        Expr::Field(name) => Some((name, is_null)),
        _ => None,
    }
}

fn either(queries: Vec<Value>) -> Value {
    json!({"bool": {"should": Value::Array(queries), "minimum_should_match": 1}})
}

fn not(query: Value) -> Value {
    json!({"bool": {"must_not": Value::Array(vec![query])}})
}

#[cfg(test)]
mod tests;
