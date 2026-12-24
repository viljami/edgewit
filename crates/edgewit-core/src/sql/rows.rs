//! The columns and rows of a `SELECT` (ADR 0046): each column's name, alias and SQL type, and each hit's values
//! read from its source in the column's type, as the SQL plugin answers them.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    expression::{Bound, Context, Dialect, Expr, bind},
    kind::Kind,
    parser::{Columns, Expression, Function, Item, Select},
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
    pub kind: Kind,
    /// For a computed column, its expression and the fields it reads.
    pub computed: Option<Computed>,
}

/// An expression column (ADR 0050): the expression, ready to run, and each field it reads.
#[derive(Debug, Clone)]
pub struct Computed {
    pub expr: Expr,
    pub fields: Vec<Column>,
    pub bound: Bound,
}

impl PartialEq for Computed {
    fn eq(&self, other: &Self) -> bool {
        self.expr == other.expr && self.fields == other.fields
    }
}

impl Eq for Computed {}

impl Column {
    /// A column of a field, or of a value that is no expression, named `name`.
    #[must_use]
    pub fn plain(name: impl Into<String>, kind: impl Into<Kind>) -> Self {
        let name = name.into();
        Self {
            path: name.clone(),
            name,
            alias: None,
            kind: kind.into(),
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
        entry.insert("type".into(), self.kind.name().into());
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
                    let computed = computed(&column.item, mappings)?;
                    Ok(Column {
                        name: column.item.name().to_owned(),
                        alias: column.alias.clone(),
                        path: mappings.target(column.item.name()).into_owned(),
                        kind: match &computed {
                            Some(computed) => computed.bound.kind.clone(),
                            None => kind_of(&column.item, mappings)?.into(),
                        },
                        computed,
                    })
                })
                .collect::<Result<Vec<_>, SqlError>>()?;
            refuse_computed(select, &columns)?;
            Ok(columns)
        }
    }
}

/// The expression of a computed column, with the fields it reads.
fn computed(item: &Item, mappings: &Mappings) -> Result<Option<Computed>, SqlError> {
    let Item::Expression(expression) = item else {
        return Ok(None);
    };
    let bound = bind(&expression.expr, Dialect::Sql, &|name| {
        field_kind(name, mappings).map(Kind::from)
    })?;
    let mut names = Vec::new();
    expression.expr.fields(&mut names);
    let fields = names
        .into_iter()
        .filter_map(|name| Column::of_field(name, mappings))
        .collect();
    Ok(Some(Computed {
        expr: expression.expr.clone(),
        fields,
        bound,
    }))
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

/// The type of the field `name`, of the ones the SQL plugin knows: the id and the index of a document, but no other
/// metadata.
fn field_kind(name: &str, mappings: &Mappings) -> Result<FieldType, SqlError> {
    fields::lookup(mappings, name)
        .filter(|_| name != fields::SEQ_NO)
        .cloned()
        .ok_or_else(|| SqlError::unknown_field(name))
}

/// The type of a column's values: the field's, or the aggregate's (`count` a `long`, `avg` a `double`, the others
/// the field's).
fn kind_of(item: &Item, mappings: &Mappings) -> Result<FieldType, SqlError> {
    match item {
        Item::Field(name) | Item::Expression(Expression { name, .. }) => field_kind(name, mappings),
        Item::Aggregate(aggregate) => {
            let field = aggregate.field.as_deref();
            let kind = field.map(|name| field_kind(name, mappings)).transpose()?;
            Ok(match aggregate.function {
                Function::Count => FieldType::Long,
                Function::Avg => FieldType::Double,
                Function::Sum | Function::Min | Function::Max => kind.unwrap_or(FieldType::Long),
            })
        }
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
///
/// # Errors
///
/// Those of a computed column's value.
pub fn row(columns: &[Column], source: &Value, context: &Context) -> Result<Vec<Value>, SqlError> {
    let read = |column: &Column| {
        value_at(source, &column.path).map_or(Value::Null, |value| cell(&column.kind, value))
    };
    columns
        .iter()
        .map(|column| match &column.computed {
            Some(computed) => computed.bound.evaluate(context, &|name| {
                let field = computed.fields.iter().find(|field| field.name == name);
                field.map_or(Value::Null, read)
            }),
            None => Ok(read(column)),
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
#[must_use]
pub fn cell(kind: &Kind, value: &Value) -> Value {
    match kind {
        Kind::Field(kind) => field_cell(kind, value),
        _ => value.clone(),
    }
}

/// A source value of a field of the type `kind`, as a column shows it.
pub fn field_cell(kind: &FieldType, value: &Value) -> Value {
    if let Value::Array(items) = value
        && !matches!(kind, FieldType::GeoPoint | FieldType::Knn(_))
    {
        return items
            .first()
            .map_or(Value::Null, |first| field_cell(kind, first));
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
        | FieldType::Percolator
        | FieldType::GeoShape(_)
        | FieldType::Range(_)
        | FieldType::Completion(_)
        | FieldType::Knn(_)
        | FieldType::Alias(_) => value.clone(),
        FieldType::Multi(_) => field_cell(kind.main(), value),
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
