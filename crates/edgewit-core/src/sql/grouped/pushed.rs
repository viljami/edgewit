//! Groups from the buckets of a search: a `composite` of what the keys read, paged by `after`, with a metric for each
//! aggregate. A key that is an expression is computed on each bucket, and buckets with the same keys become one group.
//! A time that only counts by the day is read by the day, so that there are no more buckets than days.

use serde_json::{Map, Value, json};

use super::{Grouping, Groups};
use crate::{
    fields,
    mapping::{FieldType, Mappings},
    sql::{
        SqlError, dsl,
        expression::{
            Answer, Bound, Call, Context, Dialect, Expr, Function, Unit, bind, finest_unit,
        },
        filter::{Filter, filter},
        kind::Kind,
        rows,
    },
};

/// Groups asked for per page of the `composite`.
pub const PAGE: u64 = 1000;

/// The most values that keys read: there are two searches for each more, one for the documents without it.
const READS: usize = 4;

/// The searches that count the groups of a statement.
#[derive(Debug, Clone)]
pub struct Pushed {
    query: Value,
    reads: Vec<Read>,
    /// The keys, on what is read of a bucket.
    keys: Vec<Bound>,
    metrics: Map<String, Value>,
}

/// A value of the buckets: the field it is of, its type, and how the `composite` groups by it.
#[derive(Debug, Clone, PartialEq)]
struct Read {
    field: String,
    kind: Kind,
    source: Value,
}

impl Pushed {
    /// The searches for `grouping` of the documents that `filter` finds on an index with `mappings`; `None` where the
    /// hits must be read.
    ///
    /// # Errors
    ///
    /// A field the index does not have.
    pub fn new(
        grouping: &Grouping,
        found: &Filter,
        (mappings, context): (&Mappings, &Context),
    ) -> Result<Option<Self>, SqlError> {
        if !found.rest.is_empty() {
            return Ok(None);
        }
        let mut reader = Reader {
            mappings,
            dialect: context.dialect,
            reads: Vec::new(),
        };
        let mut keys = Vec::new();
        for (expr, bound) in &grouping.keys {
            let Some(key) = reader.key(expr, bound)? else {
                return Ok(None);
            };
            let reads = &reader.reads;
            keys.push(bind(&key, context.dialect, &|name| {
                let read = place(name).and_then(|at| reads.get(at));
                read.map(|read| read.kind.clone())
                    .ok_or_else(|| SqlError::unknown_field(name))
            })?);
        }
        if reader.reads.len() > READS {
            return Ok(None);
        }
        let is_plain = grouping
            .keys
            .iter()
            .all(|(expr, _)| matches!(expr, Expr::Field(_)));
        let mut metrics = Map::new();
        for (number, call) in grouping.calls.iter().enumerate() {
            let Some(metric) = metric(call, is_plain, (mappings, context))? else {
                return Ok(None);
            };
            if !metric.is_null() {
                metrics.insert(format!("a{number}"), metric);
            }
        }
        Ok(Some(Self {
            query: found.query.clone(),
            reads: reader.reads,
            keys,
            metrics,
        }))
    }

    /// The ways a document can lack the values that are read: one pass of searches for each, `true` where a value is
    /// missing.
    #[must_use]
    pub fn passes(&self) -> Vec<Vec<bool>> {
        let count = self.reads.len();
        (0..1_u64 << count)
            .map(|mask| (0..count).map(|number| mask >> number & 1 == 1).collect())
            .collect()
    }

    /// The search body of one page of the pass `missing`: no hits, the documents without the missing values, and the
    /// aggregations, after the key `after`.
    #[must_use]
    pub fn body(&self, missing: &[bool], after: Option<&Value>) -> Value {
        let mut sources = Vec::new();
        let mut absent = Vec::new();
        for (number, (read, missing)) in self.reads.iter().zip(missing).enumerate() {
            if *missing {
                absent.push(json!({"exists": {"field": read.field}}));
            } else {
                sources.push(json!({format!("g{number}"): read.source}));
            }
        }
        let query = if absent.is_empty() {
            self.query.clone()
        } else {
            json!({"bool": {"filter": [self.query], "must_not": absent}})
        };
        if sources.is_empty() {
            return json!({"size": 0, "track_total_hits": true, "query": query, "aggs": self.metrics});
        }
        let mut composite = json!({"size": PAGE, "sources": sources});
        if let Some(after) = after {
            composite["after"] = after.clone();
        }
        json!({"size": 0, "query": query, "aggs": {"groups": {"composite": composite, "aggs": self.metrics}}})
    }

    /// Adds the groups of one page's answer in the pass `missing` to `groups`, and gives the key to ask the next page
    /// after, when there may be one.
    ///
    /// # Errors
    ///
    /// A key that cannot be computed.
    pub fn add(
        &self,
        grouping: &Grouping,
        groups: &mut Groups,
        context: &Context,
        (missing, answer): (&[bool], &Value),
    ) -> Result<Option<Value>, SqlError> {
        let aggregations = &answer["aggregations"];
        if missing.iter().all(|missing| *missing) {
            let count = answer["hits"]["total"]["value"].as_u64().unwrap_or(0);
            if count > 0 {
                let read = |_: usize| Value::Null;
                self.bucket(grouping, groups, context, (&read, count, aggregations))?;
            }
            return Ok(None);
        }
        let found = &aggregations["groups"];
        let buckets = found["buckets"].as_array().map_or(&[][..], Vec::as_slice);
        for bucket in buckets {
            let read = |at: usize| {
                let key = &bucket["key"][format!("g{at}")];
                self.reads
                    .get(at)
                    .map_or(Value::Null, |read| shown(&read.kind, key))
            };
            let count = bucket["doc_count"].as_u64().unwrap_or(0);
            self.bucket(grouping, groups, context, (&read, count, bucket))?;
        }
        let more = u64::try_from(buckets.len()).unwrap_or(u64::MAX) >= PAGE;
        Ok(found.get("after_key").filter(|_| more).cloned())
    }

    /// Adds the bucket of `count` documents whose values `read` gives to its group.
    fn bucket(
        &self,
        grouping: &Grouping,
        groups: &mut Groups,
        context: &Context,
        (read, count, metrics): (&dyn Fn(usize) -> Value, u64, &Value),
    ) -> Result<(), SqlError> {
        let field = |name: &str| place(name).map_or(Value::Null, read);
        let keys = self
            .keys
            .iter()
            .map(|key| key.evaluate(context, &field))
            .collect::<Result<_, _>>()?;
        let tallies = groups.at(keys, &grouping.calls);
        for (number, (tally, call)) in tallies.iter_mut().zip(&grouping.calls).enumerate() {
            let mut metric = &metrics[format!("a{number}")];
            let mut count = count;
            if call.filter.is_some() {
                count = metric["doc_count"].as_u64().unwrap_or(0);
                metric = &metric["of"];
            }
            tally.merge(call, Answer { count, metric });
        }
        Ok(())
    }
}

/// Reads what keys need of the buckets.
struct Reader<'a> {
    mappings: &'a Mappings,
    dialect: Dialect,
    reads: Vec<Read>,
}

impl Reader<'_> {
    /// `expr`, a key, on what is read of a bucket; `None` where the buckets would be as many as the documents.
    fn key(&mut self, expr: &Expr, bound: &Bound) -> Result<Option<Expr>, SqlError> {
        match expr {
            Expr::Field(name) => {
                let field = dsl::exact(name, self.mappings)?;
                if self.dialect == Dialect::Ppl && self.has_no_buckets(&field) {
                    return Ok(None);
                }
                let kind = bound.kind.clone();
                let source = json!({"terms": {"field": field}});
                return Ok(Some(self.read(Read {
                    field,
                    kind,
                    source,
                })));
            }
            Expr::Span(inner, step) if bound.kind.rank().is_some() => {
                let Expr::Field(name) = &**inner else {
                    return Ok(None);
                };
                let field = dsl::exact(name, self.mappings)?;
                let source = json!({"histogram": {"field": field, "interval": step.size}});
                let kind = bound.kind.clone();
                return Ok(Some(self.read(Read {
                    field,
                    kind,
                    source,
                })));
            }
            _ => {}
        }
        let mut names = Vec::new();
        expr.fields(&mut names);
        names.sort();
        names.dedup();
        let mut placed = Vec::new();
        for name in names {
            let field = dsl::exact(&name, self.mappings)?;
            let kind = dsl::known(&field, self.mappings)?.clone();
            let source = match &kind {
                FieldType::Keyword | FieldType::Boolean => json!({"terms": {"field": field}}),
                FieldType::Date(_) => {
                    let interval = match finest_unit(expr, &name) {
                        Some(Unit::Second) => "1s",
                        Some(Unit::Minute) => "1m",
                        Some(Unit::Hour) => "1h",
                        Some(Unit::Microsecond) | None => return Ok(None),
                        Some(_) => "1d",
                    };
                    json!({"date_histogram": {"field": field, "fixed_interval": interval}})
                }
                _ => return Ok(None),
            };
            let kind = kind.into();
            placed.push((
                name,
                self.read(Read {
                    field,
                    kind,
                    source,
                }),
            ));
        }
        Ok(Some(expr.replaced(&|part| {
            match part {
                Expr::Field(name) => placed
                    .iter()
                    .find(|(read, _)| read == name)
                    .map(|(_, read)| read.clone()),
                _ => None,
            }
        })))
    }

    /// Whether a `composite` cannot group by `field`.
    fn has_no_buckets(&self, field: &str) -> bool {
        !matches!(
            fields::lookup(self.mappings, field),
            Some(
                FieldType::Keyword
                    | FieldType::Boolean
                    | FieldType::Ip
                    | FieldType::Date(_)
                    | FieldType::DateNanos(_)
                    | FieldType::Long
                    | FieldType::Integer
                    | FieldType::Short
                    | FieldType::Byte
                    | FieldType::Double
                    | FieldType::Float
                    | FieldType::HalfFloat
                    | FieldType::ScaledFloat(_)
            )
        )
    }

    /// The place of `read`, as a field of a bucket.
    fn read(&mut self, read: Read) -> Expr {
        let at = self.reads.iter().position(|known| *known == read);
        let at = at.unwrap_or_else(|| {
            self.reads.push(read);
            self.reads.len() - 1
        });
        Expr::Field(format!("{READ}{at}"))
    }
}

/// What starts the names of a bucket's values.
const READ: &str = "\u{0}r";

fn place(name: &str) -> Option<usize> {
    name.strip_prefix(READ)?.parse().ok()
}

/// The aggregation of `call`, `null` for one that the count of documents answers, or `None` where no search has it.
/// Unless the keys are plain fields a group may have several buckets, and only what can be added up is asked for.
fn metric(
    call: &Call,
    is_plain: bool,
    (mappings, context): (&Mappings, &Context),
) -> Result<Option<Value>, SqlError> {
    let aggregate = &call.aggregate;
    let mut metric = Value::Null;
    if let Some(argument) = &aggregate.argument {
        let Expr::Field(name) = argument else {
            return Ok(None);
        };
        let field = dsl::exact(name, mappings)?;
        let kind = Kind::from(dsl::known(&field, mappings)?.clone());
        let is_number = kind.rank().is_some();
        let is_number_or_time = is_number || kind.core() == "TIMESTAMP";
        // SQL's functions of numbers take nothing else, and so leave the refusal to the search.
        let sql = context.dialect == Dialect::Sql;
        metric = match aggregate.function {
            Function::Count if aggregate.distinct && !is_plain => return Ok(None),
            Function::Count if !sql && matches!(kind, Kind::Field(FieldType::Text(_))) => {
                return Ok(None);
            }
            Function::Count if aggregate.distinct => json!({"cardinality": {"field": field}}),
            Function::Count => json!({"value_count": {"field": field}}),
            Function::Sum | Function::Avg if is_number_or_time => {
                json!({"stats": {"field": field}})
            }
            Function::VarPop | Function::VarSamp | Function::StddevPop | Function::StddevSamp
                if is_number =>
            {
                json!({"extended_stats": {"field": field}})
            }
            Function::Min if sql || is_number_or_time => json!({"min": {"field": field}}),
            Function::Max if sql || is_number_or_time => json!({"max": {"field": field}}),
            Function::Percentile(percent) if is_number && is_plain => {
                json!({"percentiles": {"field": field, "percents": [percent.value()]}})
            }
            _ => return Ok(None),
        };
    }
    if let Some(condition) = &aggregate.filter {
        let filter = filter(Some(condition), mappings, context)?;
        if !filter.rest.is_empty() {
            return Ok(None);
        }
        metric = if metric.is_null() {
            json!({"filter": filter.query})
        } else {
            json!({"filter": filter.query, "aggs": {"of": metric}})
        };
    }
    Ok(Some(metric))
}

/// A bucket's key as a row has a value of the type `kind`.
fn shown(kind: &Kind, key: &Value) -> Value {
    match (kind, key) {
        (_, Value::Null) => Value::Null,
        (Kind::Field(FieldType::Date(_) | FieldType::DateNanos(_)), Value::Number(millis)) => {
            let millis = millis.as_i64().or_else(|| whole(millis));
            millis.map_or(Value::Null, |millis| rows::timestamp(millis).into())
        }
        // A `composite` shows a boolean key as 0 or 1.
        (Kind::Field(FieldType::Boolean), Value::Number(number)) => {
            (number.as_i64() == Some(1)).into()
        }
        (kind, Value::Number(number)) if kind.is_whole() && !number.is_i64() => {
            whole(number).map_or(Value::Null, Value::from)
        }
        (kind, key) => rows::cell(kind, key),
    }
}

fn whole(number: &serde_json::Number) -> Option<i64> {
    let number = number.as_f64()?;
    Some(num_traits::AsPrimitive::<i64>::as_(number.round()))
}

#[cfg(test)]
mod tests;
