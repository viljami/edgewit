//! The columns and rows of a `SELECT` (ADR 0046): each column's name, alias and SQL type, and each hit's values
//! read from its source in the column's type, as the SQL plugin answers them.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    expression::{self, Dialect, Expr},
    parser::{Columns, Function, Item, Select},
};
use crate::{
    date_format, date_render, fields, geo, java_hash,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings},
    unsigned,
};

/// One column of the answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub alias: Option<String>,
    /// Where a source has its values: at its name, or at its target's for a field alias.
    pub path: String,
    pub kind: FieldType,
    /// For a computed column, its expression and the fields it reads.
    pub computed: Option<Computed>,
}

/// An expression column (ADR 0050): the expression, and each field it reads.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Computed {
    pub expr: Expr,
    pub fields: Vec<Column>,
}

impl Column {
    /// A column of a field, or of a value that is no expression, named `name`.
    #[must_use]
    pub fn plain(name: impl Into<String>, kind: FieldType) -> Self {
        let name = name.into();
        Self {
            path: name.clone(),
            name,
            alias: None,
            kind,
            computed: None,
        }
    }

    /// The column of the field `name` of an index with `mappings`, if it has it.
    #[must_use]
    pub fn of_field(name: String, mappings: &Mappings) -> Option<Self> {
        let kind = fields::lookup(mappings, &name)?.clone();
        Some(Self {
            path: mappings.target(&name).into_owned(),
            ..Self::plain(name, kind)
        })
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
            .filter_map(|name| Column::of_field(name, mappings))
            .collect()),
        Columns::Named(named) => {
            let columns = named
                .iter()
                .map(|column| {
                    Ok(Column {
                        name: column.item.name().to_owned(),
                        alias: column.alias.clone(),
                        path: mappings.target(column.item.name()).into_owned(),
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
        .filter_map(|name| Column::of_field(name, mappings))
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
        // The SQL plugin knows the id and the index of a document alone.
        fields::lookup(mappings, name)
            .filter(|_| name != fields::SEQ_NO)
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
        FieldType::Date(_) | FieldType::DateNanos(_) => "timestamp",
        FieldType::Object(_) => "object",
        FieldType::Knn(_) => "nested",
        other => other.name(),
    }
}

/// `names`, inserted in name order, in the order a Java `HashMap` of them iterates.
#[must_use]
pub fn hash_order(mut names: Vec<String>) -> Vec<String> {
    names.sort();
    java_hash::in_map_order(&mut names, String::as_str);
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
                        .find(|field| field.name == name)
                        .and_then(|field| Some(cell(&field.kind, value_at(source, &field.path)?)))
                        .unwrap_or(Value::Null)
                };
                expression::evaluate(&computed.expr, &column.kind, Dialect::Sql, &field)
            }
            None => value_at(source, &column.path)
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
        && !matches!(kind, FieldType::GeoPoint | FieldType::Knn(_))
    {
        return items.first().map_or(Value::Null, |first| cell(kind, first));
    }
    match kind {
        FieldType::Date(format) | FieldType::DateNanos(format) => {
            date_format::millis(format.as_deref().unwrap_or(DEFAULT_DATE_FORMAT), value)
                .map_or(Value::Null, |millis| timestamp(millis).into())
        }
        FieldType::Long | FieldType::Integer | FieldType::Short | FieldType::Byte => match value {
            Value::String(text) => text.parse::<i64>().map_or(Value::Null, Value::from),
            other => other.clone(),
        },
        FieldType::UnsignedLong => unsigned::cut(value).map_or(Value::Null, Value::from),
        FieldType::Double | FieldType::Float | FieldType::HalfFloat | FieldType::ScaledFloat(_) => {
            match value {
                Value::String(text) => text.parse::<f64>().map_or(Value::Null, Value::from),
                Value::Number(number) => number.as_f64().map_or(Value::Null, Value::from),
                other => other.clone(),
            }
        }
        FieldType::GeoPoint => geo::parse_wrapped(value).map_or(
            Value::Null,
            |point| json!({"lat": point.lat, "lon": point.lon}),
        ),
        FieldType::Keyword | FieldType::Text(_) | FieldType::Ip | FieldType::Binary(_) => {
            match value {
                Value::String(_) | Value::Null | Value::Object(_) => value.clone(),
                other => other.to_string().into(),
            }
        }
        FieldType::Boolean
        | FieldType::Object(_)
        | FieldType::FlatObject
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::GeoShape(_)
        | FieldType::Range(_)
        | FieldType::Completion(_)
        | FieldType::Knn(_)
        | FieldType::Alias(_) => value.clone(),
        FieldType::Multi(_) => cell(kind.main(), value),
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
