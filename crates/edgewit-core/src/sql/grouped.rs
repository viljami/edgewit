//! Statements with `GROUP BY` or aggregates (ADR 0047): run as a search of no hits whose aggregations are a
//! `composite` of the group fields (paged by `after`) with the aggregates under it, or the aggregates alone without
//! `GROUP BY`. `HAVING`, `ORDER BY`, `LIMIT` and `OFFSET` then apply to the grouped rows.

use std::cmp::Ordering;

use serde_json::{Map, Value, json};

use super::{
    SqlError, catalog, dsl,
    expression::Context,
    filter::filter,
    parser::{Aggregate, Columns, Condition, Function, Item, Op, Order, Select, aggregate_named},
    rows::{self, Column},
};
use crate::{
    aggs::composite::value_order,
    fields,
    mapping::{FieldType, Mappings},
};

/// Groups asked for per page of the `composite`.
pub const PAGE: u64 = 1000;

/// The aggregates a grouped statement computes: those of its columns, `HAVING` and `ORDER BY`, each once.
#[must_use]
pub fn aggregates(select: &Select) -> Vec<Aggregate> {
    let mut found: Vec<Aggregate> = Vec::new();
    let mut add = |aggregate: Aggregate| {
        if !found.iter().any(|known| known.name == aggregate.name) {
            found.push(aggregate);
        }
    };
    if let Columns::Named(columns) = &select.columns {
        for column in columns {
            if let Item::Aggregate(aggregate) = &column.item {
                add(aggregate.clone());
            }
        }
    }
    let mut names = Vec::new();
    if let Some(having) = &select.having {
        fields_of(having, &mut names);
    }
    names.extend(select.order.iter().map(|order| order.field.clone()));
    for name in names {
        if let Some(aggregate) = aggregate_named(&name) {
            add(aggregate);
        }
    }
    found
}

/// The ways a group can lack its `GROUP BY` fields: one pass per subset of them, `true` where the field is missing.
/// Each pass searches its own groups, as a `composite` cannot yet show a bucket for a missing value.
#[must_use]
pub fn passes(select: &Select) -> Vec<Vec<bool>> {
    let fields = select.group.len();
    (0..1_u64 << fields)
        .map(|mask| (0..fields).map(|number| mask >> number & 1 == 1).collect())
        .collect()
}

/// The search body of one page of the pass `missing`: no hits, the `WHERE` query with the missing fields absent,
/// and the aggregations, after the key `after`.
///
/// # Errors
///
/// A field the index does not have.
pub fn body(
    select: &Select,
    aggregates: &[Aggregate],
    (mappings, context): (&Mappings, &Context),
    missing: &[bool],
    after: Option<&Value>,
) -> Result<Value, SqlError> {
    let mut metrics = Map::new();
    for (number, aggregate) in aggregates.iter().enumerate() {
        if let Some(metric) = metric(aggregate, mappings)? {
            metrics.insert(format!("a{number}"), metric);
        }
    }
    let filter = filter(select.filter.as_ref(), mappings, context)?;
    if !filter.rest.is_empty() {
        return Err(SqlError::unsupported(
            "A condition on an expression beside GROUP BY or an aggregate",
        ));
    }
    let mut query = filter.query;
    let mut sources = Vec::new();
    let mut absent = Vec::new();
    for (number, (field, missing)) in select.group.iter().zip(missing).enumerate() {
        let field = dsl::exact(field, mappings)?;
        if *missing {
            absent.push(json!({"exists": {"field": field}}));
        } else {
            sources.push(json!({format!("g{number}"): {"terms": {"field": field}}}));
        }
    }
    if !absent.is_empty() {
        query = json!({"bool": {"filter": [query], "must_not": absent}});
    }
    if sources.is_empty() {
        return Ok(json!({"size": 0, "track_total_hits": true, "query": query, "aggs": metrics}));
    }
    let mut composite = json!({"size": PAGE, "sources": sources});
    if let Some(after) = after {
        composite["after"] = after.clone();
    }
    Ok(
        json!({"size": 0, "query": query, "aggs": {"groups": {"composite": composite, "aggs": metrics}}}),
    )
}

/// The aggregation of one aggregate, or `None` for `count(*)`, which a group's document count answers.
fn metric(aggregate: &Aggregate, mappings: &Mappings) -> Result<Option<Value>, SqlError> {
    let Some(field) = &aggregate.field else {
        return Ok(None);
    };
    let field = dsl::exact(field, mappings)?;
    let kind = match aggregate.function {
        Function::Count if aggregate.distinct => "cardinality",
        Function::Count => "value_count",
        Function::Sum => "sum",
        Function::Avg => "avg",
        Function::Min => "min",
        Function::Max => "max",
    };
    Ok(Some(json!({kind: {"field": field}})))
}

/// One group: its key values (in `GROUP BY` order), its document count, and each aggregate's value.
#[derive(Debug, Clone, PartialEq)]
pub struct Group {
    pub keys: Vec<Value>,
    pub count: u64,
    pub values: Vec<Value>,
}

/// The groups of one page's answer in the pass `missing`, and the key to ask the next page after, when there may be
/// one.
#[must_use]
pub fn page(
    select: &Select,
    aggregates: &[Aggregate],
    missing: &[bool],
    answer: &Value,
) -> (Vec<Group>, Option<Value>) {
    let values = |bucket: &Value| -> Vec<Value> {
        (0..aggregates.len())
            .map(|number| bucket[format!("a{number}")]["value"].clone())
            .collect()
    };
    let aggregations = &answer["aggregations"];
    if missing.iter().all(|missing| *missing) {
        let count = answer["hits"]["total"]["value"].as_u64().unwrap_or(0);
        // Without `GROUP BY` the one group shows even when empty; a group of missing fields only when it has rows.
        let found = (select.group.is_empty() || count > 0).then(|| Group {
            keys: vec![Value::Null; select.group.len()],
            count,
            values: values(aggregations),
        });
        return (found.into_iter().collect(), None);
    }
    let groups = &aggregations["groups"];
    let buckets = groups["buckets"].as_array().cloned().unwrap_or_default();
    let found: Vec<Group> = buckets
        .iter()
        .map(|bucket| Group {
            keys: (0..select.group.len())
                .map(|number| bucket["key"][format!("g{number}")].clone())
                .collect(),
            count: bucket["doc_count"].as_u64().unwrap_or(0),
            values: values(bucket),
        })
        .collect();
    let more = u64::try_from(found.len()).unwrap_or(u64::MAX) >= PAGE;
    let after = groups.get("after_key").filter(|_| more).cloned();
    (found, after)
}

/// The rows of `groups`, in the order of their keys, missing first: each column's group key or aggregate, `null` for a field not grouped by; then `HAVING`,
/// `ORDER BY`, `OFFSET` and `LIMIT`.
#[must_use]
pub fn rows(
    select: &Select,
    columns: &[Column],
    aggregates: &[Aggregate],
    mappings: &Mappings,
    groups: &[Group],
) -> Vec<Vec<Value>> {
    let named: Vec<(Option<&str>, &Column)> = match &select.columns {
        Columns::Named(items) => items
            .iter()
            .map(|item| item.alias.as_deref())
            .zip(columns)
            .collect(),
        Columns::All => columns.iter().map(|column| (None, column)).collect(),
    };
    let mut groups: Vec<&Group> = groups.iter().collect();
    groups.sort_by(|left, right| {
        left.keys
            .iter()
            .zip(&right.keys)
            .map(|(left, right)| value_order(Some(left), Some(right)))
            .find(|ordering| ordering.is_ne())
            .unwrap_or(Ordering::Equal)
    });
    let mut table: Vec<(Map<String, Value>, Vec<Value>)> = groups
        .into_iter()
        .map(|group| {
            let mut by_name = Map::new();
            for (field, key) in select.group.iter().zip(&group.keys) {
                let shown = fields::lookup(mappings, field)
                    .map_or_else(|| key.clone(), |kind| shown(kind, key));
                by_name.insert(field.clone(), shown);
            }
            for (aggregate, value) in aggregates.iter().zip(&group.values) {
                by_name.insert(
                    aggregate.name.clone(),
                    aggregate_value(aggregate, value, group.count, mappings),
                );
            }
            let row: Vec<Value> = named
                .iter()
                .map(|(alias, column)| {
                    let value = by_name.get(&column.name).cloned().unwrap_or(Value::Null);
                    if let Some(alias) = alias {
                        by_name.insert((*alias).to_owned(), value.clone());
                    }
                    value
                })
                .collect();
            (by_name, row)
        })
        .collect();
    if let Some(having) = &select.having {
        table.retain(|(by_name, _)| holds(having, by_name));
    }
    if !select.order.is_empty() {
        table.sort_by(|(left, _), (right, _)| compare_rows(&select.order, left, right));
    }
    let offset = usize::try_from(select.offset).unwrap_or(usize::MAX);
    let limit = select.limit.map_or(usize::MAX, |limit| {
        usize::try_from(limit).unwrap_or(usize::MAX)
    });
    table
        .into_iter()
        .skip(offset)
        .take(limit)
        .map(|(_, row)| row)
        .collect()
}

/// A group key as its column shows it.
fn shown(kind: &FieldType, key: &Value) -> Value {
    match (kind, key) {
        (FieldType::Date(_) | FieldType::DateNanos(_), Value::Number(millis)) => millis
            .as_f64()
            .map_or(Value::Null, |millis| rows::timestamp(whole(millis)).into()),
        (_, Value::Null) => Value::Null,
        // A `composite` shows a boolean key as 0 or 1.
        (FieldType::Boolean, Value::Number(number)) => (number.as_i64() == Some(1)).into(),
        _ => rows::field_cell(kind, key),
    }
}

/// An aggregate's value as its column shows it: counts and integer sums whole, dates as timestamps.
fn aggregate_value(aggregate: &Aggregate, value: &Value, count: u64, mappings: &Mappings) -> Value {
    if aggregate.function == Function::Count {
        return match aggregate.field {
            None => count.into(),
            Some(_) => value
                .as_f64()
                .map_or(Value::Null, |number| whole(number).into()),
        };
    }
    let Some(number) = value.as_f64() else {
        return Value::Null;
    };
    if aggregate.function == Function::Avg {
        return number.into();
    }
    let kind = aggregate
        .field
        .as_deref()
        .and_then(|field| fields::lookup(mappings, field));
    match kind {
        Some(FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte) => {
            whole(number).into()
        }
        Some(FieldType::Date(_) | FieldType::DateNanos(_)) => rows::timestamp(whole(number)).into(),
        _ => number.into(),
    }
}

fn whole(number: f64) -> i64 {
    // Aggregates of whole numbers are whole; the cast saturates where an f64 is out of i64's range.
    num_traits::AsPrimitive::<i64>::as_(number.round())
}

/// The names a condition reads.
pub(crate) fn fields_of(condition: &Condition, names: &mut Vec<String>) {
    match condition {
        Condition::And(left, right) | Condition::Or(left, right) => {
            fields_of(left, names);
            fields_of(right, names);
        }
        Condition::Not(inner) => fields_of(inner, names),
        Condition::Compare { field, .. }
        | Condition::In { field, .. }
        | Condition::Between { field, .. }
        | Condition::Like { field, .. }
        | Condition::Null { field, .. } => names.push(field.clone()),
    }
}

/// Whether a grouped row, by column name, meets `condition`. A comparison with `null` is not met.
pub(crate) fn holds(condition: &Condition, row: &Map<String, Value>) -> bool {
    let value = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
    match condition {
        Condition::And(left, right) => holds(left, row) && holds(right, row),
        Condition::Or(left, right) => holds(left, row) || holds(right, row),
        Condition::Not(inner) => !holds(inner, row),
        Condition::Compare {
            field,
            op,
            value: wanted,
        } => compare(&value(field), wanted).is_some_and(|ordering| match op {
            Op::Eq => ordering == Ordering::Equal,
            Op::Ne => ordering != Ordering::Equal,
            Op::Lt => ordering == Ordering::Less,
            Op::Le => ordering != Ordering::Greater,
            Op::Gt => ordering == Ordering::Greater,
            Op::Ge => ordering != Ordering::Less,
        }),
        Condition::In {
            field,
            values,
            negated,
        } => {
            let found = values
                .iter()
                .any(|wanted| compare(&value(field), wanted) == Some(Ordering::Equal));
            found != *negated
        }
        Condition::Between {
            field,
            low,
            high,
            negated,
        } => {
            let actual = value(field);
            let within = compare(&actual, low).is_some_and(|ordering| ordering != Ordering::Less)
                && compare(&actual, high).is_some_and(|ordering| ordering != Ordering::Greater);
            within != *negated
        }
        Condition::Like {
            field,
            pattern,
            negated,
        } => {
            let matched = value(field)
                .as_str()
                .is_some_and(|text| catalog::like(&text.to_lowercase(), &pattern.to_lowercase()));
            matched != *negated
        }
        Condition::Null { field, negated } => value(field).is_null() != *negated,
    }
}

/// How two values compare: numbers as numbers, strings and booleans as themselves; `None` with `null` or across
/// kinds.
pub(crate) fn compare(left: &Value, right: &Value) -> Option<Ordering> {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => left.as_f64()?.partial_cmp(&right.as_f64()?),
        (Value::String(left), Value::String(right)) => Some(left.cmp(right)),
        (Value::Bool(left), Value::Bool(right)) => Some(left.cmp(right)),
        _ => None,
    }
}

/// The order of two values: `null` first or last whichever way the others go.
pub(crate) fn compare_values(
    (left, right): (&Value, &Value),
    ascending: bool,
    nulls_first: bool,
) -> Ordering {
    let null = if nulls_first {
        Ordering::Less
    } else {
        Ordering::Greater
    };
    match (left.is_null(), right.is_null()) {
        (true, true) => Ordering::Equal,
        (true, false) => null,
        (false, true) => null.reverse(),
        (false, false) => {
            let ordering = compare(left, right).unwrap_or(Ordering::Equal);
            if ascending {
                ordering
            } else {
                ordering.reverse()
            }
        }
    }
}

/// The order of two grouped rows by `order`: `null` first or last as each order asks.
pub(crate) fn compare_rows(
    order: &[Order],
    left: &Map<String, Value>,
    right: &Map<String, Value>,
) -> Ordering {
    for by in order {
        let (left, right) = (
            left.get(&by.field).unwrap_or(&Value::Null),
            right.get(&by.field).unwrap_or(&Value::Null),
        );
        let ordering = compare_values((left, right), by.ascending, by.nulls_first);
        if ordering != Ordering::Equal {
            return ordering;
        }
    }
    Ordering::Equal
}

#[cfg(test)]
mod tests;
