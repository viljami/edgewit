//! The columns and rows of a `SELECT` (ADR 0046): each column's name, alias and SQL type, and each hit's values
//! read from its source in the column's type, as the SQL plugin answers them.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    expression::{self, Dialect, Expr},
    parser::{Columns, Function, Item, Select},
};
use crate::{
    date_format, date_render, fields, geo,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings},
};

/// One column of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub alias: Option<String>,
    pub kind: FieldType,
    /// For a computed column, its expression and the fields it reads.
    pub computed: Option<Computed>,
}

/// An expression column (ADR 0050): the expression, and the name and type of each field it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computed {
    pub expr: Expr,
    pub fields: Vec<(String, FieldType)>,
}

impl Column {
    /// A column of a field, or of a value that is no expression, named `name`.
    #[must_use]
    pub fn plain(name: impl Into<String>, kind: FieldType) -> Self {
        Self {
            name: name.into(),
            alias: None,
            kind,
            computed: None,
        }
    }
}

impl Column {
    /// The column as the answer's `schema` lists it.
    #[must_use]
    pub fn schema(&self) -> Value {
        let mut entry = Map::new();
        entry.insert("name".into(), self.name.clone().into());
        if let Some(alias) = &self.alias {
            entry.insert("alias".into(), alias.clone().into());
        }
        entry.insert("type".into(), type_name(&self.kind).into());
        Value::Object(entry)
    }
}

/// The columns of `select` on an index with `mappings`: `*` is every top-level field, in the order OpenSearch's
/// field map (a Java `HashMap`) gives them.
///
/// # Errors
///
/// A column, condition or order field the index does not have.
pub fn columns(select: &Select, mappings: &Mappings) -> Result<Vec<Column>, SqlError> {
    match &select.columns {
        Columns::All => Ok(hash_order(mappings.properties.keys().cloned().collect())
            .into_iter()
            .filter_map(|name| {
                let kind = mappings.properties.get(&name)?.clone();
                Some(Column::plain(name, kind))
            })
            .collect()),
        Columns::Named(named) => {
            let columns = named
                .iter()
                .map(|column| {
                    Ok(Column {
                        name: column.item.name().to_owned(),
                        alias: column.alias.clone(),
                        kind: kind_of(&column.item, mappings)?,
                        computed: computed(&column.item, mappings),
                    })
                })
                .collect::<Result<Vec<_>, SqlError>>()?;
            refuse_computed(select, &columns)?;
            Ok(columns)
        }
    }
}

/// The expression of a computed column, with the fields it reads.
fn computed(item: &Item, mappings: &Mappings) -> Option<Computed> {
    let Item::Expression(expression) = item else {
        return None;
    };
    let mut names = Vec::new();
    expression.expr.fields(&mut names);
    let fields = names
        .into_iter()
        .filter_map(|name| {
            let kind = fields::lookup(mappings, &name)?.clone();
            Some((name, kind))
        })
        .collect();
    Some(Computed {
        expr: expression.expr.clone(),
        fields,
    })
}

/// Refuses what Edgewit does not do with computed columns yet: group or aggregate beside them, or order by them.
fn refuse_computed(select: &Select, columns: &[Column]) -> Result<(), SqlError> {
    let computed: Vec<&Column> = columns
        .iter()
        .filter(|column| column.computed.is_some())
        .collect();
    if computed.is_empty() {
        return Ok(());
    }
    if select.is_grouped() {
        return Err(SqlError::unsupported(
            "An expression column beside GROUP BY or an aggregate",
        ));
    }
    let named = |field: &str| {
        computed
            .iter()
            .any(|column| column.name == field || column.alias.as_deref() == Some(field))
    };
    if select.order.iter().any(|order| named(&order.field)) {
        return Err(SqlError::unsupported("An ORDER BY on an expression column"));
    }
    Ok(())
}

/// The type of a column's values: the field's, or the aggregate's (`count` a `long`, `avg` a `double`, the others
/// the field's).
fn kind_of(item: &Item, mappings: &Mappings) -> Result<FieldType, SqlError> {
    let field = |name: &str| {
        fields::lookup(mappings, name)
            .cloned()
            .ok_or_else(|| SqlError::unknown_field(name))
    };
    match item {
        Item::Field(name) => field(name),
        Item::Expression(expression) => expression::kind(&expression.expr, Dialect::Sql, &field),
        Item::Aggregate(aggregate) => {
            let kind = aggregate.field.as_deref().map(field).transpose()?;
            Ok(match aggregate.function {
                Function::Count => FieldType::Long,
                Function::Avg => FieldType::Double,
                Function::Sum | Function::Min | Function::Max => kind.unwrap_or(FieldType::Long),
            })
        }
    }
}

/// The SQL type name OpenSearch's SQL gives a field type.
#[must_use]
pub fn type_name(kind: &FieldType) -> &'static str {
    match kind {
        FieldType::Date(_) => "timestamp",
        FieldType::Object(_) => "object",
        other => other.name(),
    }
}

/// `names`, inserted in name order, in the order a Java `HashMap` of them iterates: by bucket of `String.hashCode`,
/// spread as `HashMap.hash` does, in a table grown from 16 by doubling while more than three quarters full.
#[must_use]
pub fn hash_order(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    let mut capacity: u32 = 16;
    while names.len() * 4 > usize::try_from(capacity).unwrap_or(usize::MAX) * 3 {
        capacity *= 2;
    }
    let bucket = |name: &String| {
        let hash = name.encode_utf16().fold(0_u32, |hash, unit| {
            hash.wrapping_mul(31).wrapping_add(u32::from(unit))
        });
        (hash ^ (hash >> 16)) & (capacity - 1)
    };
    names.sort_by_key(bucket);
    names
}

/// One hit's row: each column's value in `source`, or `null`.
#[must_use]
pub fn row(columns: &[Column], source: &Value) -> Vec<Value> {
    columns
        .iter()
        .map(|column| match &column.computed {
            Some(computed) => {
                let field = |name: &str| {
                    computed
                        .fields
                        .iter()
                        .find(|(field, _)| field == name)
                        .and_then(|(_, kind)| Some(cell(kind, value_at(source, name)?)))
                        .unwrap_or(Value::Null)
                };
                expression::evaluate(&computed.expr, &column.kind, Dialect::Sql, &field)
            }
            None => value_at(source, &column.name)
                .map_or(Value::Null, |value| cell(&column.kind, value)),
        })
        .collect()
}

/// The value at the dotted `path` of `source`, through objects or under a key that holds the dots.
#[must_use]
pub fn value_at<'a>(source: &'a Value, path: &str) -> Option<&'a Value> {
    if let Some(found) = source.get(path) {
        return Some(found);
    }
    let (head, rest) = path.split_once('.')?;
    value_at(source.get(head)?, rest)
}

/// A source value as its column shows it.
pub fn cell(kind: &FieldType, value: &Value) -> Value {
    if let Value::Array(items) = value
        && !matches!(kind, FieldType::GeoPoint)
    {
        return items.first().map_or(Value::Null, |first| cell(kind, first));
    }
    match kind {
        FieldType::Date(format) => {
            date_format::millis(format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT), value)
                .map_or(Value::Null, |millis| timestamp(millis).into())
        }
        FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte => match value {
            Value::String(text) => text.parse::<i64>().map_or(Value::Null, Value::from),
            other => other.clone(),
        },
        FieldType::Double | FieldType::Float => match value {
            Value::String(text) => text.parse::<f64>().map_or(Value::Null, Value::from),
            Value::Number(number) => number.as_f64().map_or(Value::Null, Value::from),
            other => other.clone(),
        },
        FieldType::GeoPoint => geo::parse(value, "").map_or(
            Value::Null,
            |point| json!({"lat": point.lat, "lon": point.lon}),
        ),
        FieldType::Keyword | FieldType::Text(_) | FieldType::Ip => match value {
            Value::String(_) | Value::Null | Value::Object(_) => value.clone(),
            other => other.to_string().into(),
        },
        FieldType::Boolean | FieldType::Object(_) => value.clone(),
    }
}

/// `yyyy-MM-dd HH:mm:ss`, with the milliseconds when there are any, trailing zeros dropped, in UTC.
#[must_use]
pub fn timestamp(millis: i64) -> String {
    let whole = date_render::render("yyyy-MM-dd HH:mm:ss", millis);
    let fraction = millis.rem_euclid(1000);
    if fraction == 0 {
        return whole;
    }
    let digits = format!("{fraction:03}");
    format!("{whole}.{}", digits.trim_end_matches('0'))
}

#[cfg(test)]
mod tests;
