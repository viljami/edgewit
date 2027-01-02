//! The columns and rows of a `SELECT` (ADR 0046): each column's name, alias and SQL type, and each hit's values
//! read from its source in the column's type, as the SQL plugin answers them.

use serde_json::{Map, Value, json};

use super::{
    SqlError,
    expression::{Bound, Context, Dialect, Expr, bind},
    kind::Kind,
    limits,
    parser::{Item, Select},
};
use crate::{
    date_format, date_render, fields, geo, java_hash,
    mapping::{DEFAULT_DATE_FORMAT, FieldType, Mappings},
    unsigned,
};

/// The score of a hit, which a statement reads as a field.
pub const SCORE: &str = "_score";

/// What the names of the queries start with that a hit tells of, each followed by the function that asks for it.
pub const MATCHED: &str = "full text ";

/// What a source has the highlighted parts of its hit under.
pub const HIGHLIGHTED: &str = "highlighted parts";

/// The type of `name` where a hit has it besides its fields.
fn of_hit(name: &str) -> Option<&'static FieldType> {
    match name {
        SCORE => Some(&FieldType::Float),
        HIGHLIGHTED => Some(&FieldType::FlatObject),
        _ => name.starts_with(MATCHED).then_some(&FieldType::Boolean),
    }
}

/// The type of `name`, a field of an index with `mappings` or something else that its hits have.
#[must_use]
pub fn known<'a>(name: &str, mappings: &'a Mappings) -> Option<&'a FieldType> {
    of_hit(name).or_else(|| fields::lookup(mappings, name))
}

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

impl Computed {
    /// `expr` on an index with `mappings`.
    ///
    /// # Errors
    ///
    /// A field the index does not have, and a function or an operator given what it does not take.
    pub fn new(expr: &Expr, mappings: &Mappings, dialect: Dialect) -> Result<Self, SqlError> {
        let bound = bind(expr, dialect, &|name| {
            field_kind(name, mappings).map(Kind::from)
        })?;
        let mut names = Vec::new();
        expr.fields(&mut names);
        let fields = names
            .into_iter()
            .filter_map(|name| Column::of_field(name, mappings))
            .collect();
        Ok(Self {
            expr: expr.clone(),
            fields,
            bound,
        })
    }

    /// `expr`, a condition, on an index with `mappings`.
    ///
    /// # Errors
    ///
    /// Those of [`Computed::new`], and an expression that is true of nothing, such as a number.
    pub fn condition(expr: &Expr, mappings: &Mappings, dialect: Dialect) -> Result<Self, SqlError> {
        let found = Self::new(expr, mappings, dialect)?;
        check_condition(expr, &found.bound)?;
        Ok(found)
    }

    /// The value on the hit with `source`.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn value(&self, source: &Value, context: &Context) -> Result<Value, SqlError> {
        self.bound
            .evaluate(context, &|name| self.read(name, source))
    }

    /// Whether the hit with `source` meets the expression, a condition.
    ///
    /// # Errors
    ///
    /// A value that cannot be computed.
    pub fn is_met(&self, source: &Value, context: &Context) -> Result<bool, SqlError> {
        self.bound.is_met(context, &|name| self.read(name, source))
    }

    fn read(&self, name: &str, source: &Value) -> Value {
        let field = self.fields.iter().find(|field| field.name == name);
        field.map_or(Value::Null, |field| field.read(source))
    }
}

/// Checks that `expr`, typed as `bound`, is true or false of a row.
pub(crate) fn check_condition(expr: &Expr, bound: &Bound) -> Result<(), SqlError> {
    let kind = bound.kind.core();
    if matches!(kind, "BOOLEAN" | "UNDEFINED") || matches!(expr, Expr::Regexp(..)) {
        return Ok(());
    }
    Err(SqlError::semantic(format!(
        "A condition must be a boolean, but got [{kind}]"
    )))
}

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
        let kind = shown(&name, known(&name, mappings)?, mappings);
        Some(Self {
            path: fields::source_path(mappings, &mappings.target(&name)).to_owned(),
            ..Self::plain(name, kind)
        })
    }
}

/// The type of the column of the field `name`, of the type `kind`: several objects where it is `nested`.
fn shown(name: &str, kind: &FieldType, mappings: &Mappings) -> Kind {
    match kind {
        FieldType::Object(_) if mappings.is_nested(&mappings.target(name)) => Kind::Parts,
        kind => kind.clone().into(),
    }
}

impl Column {
    /// The field's value in `source`.
    pub(super) fn read(&self, source: &Value) -> Value {
        first_at(source, &self.path).map_or(Value::Null, |value| cell(&self.kind, value))
    }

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
    let columns = select.columns.each(|| every(mappings));
    columns
        .into_iter()
        .map(|column| {
            let name = column.item.name();
            let computed = computed(&column.item, mappings)?;
            Ok(Column {
                name: name.to_owned(),
                path: fields::source_path(mappings, &mappings.target(name)).to_owned(),
                kind: match &computed {
                    Some(computed) => computed.bound.kind.clone(),
                    None => shown(name, &field_kind(name, mappings)?, mappings),
                },
                computed,
                alias: column.alias,
            })
        })
        .collect()
}

/// The expression of a computed column, with the fields it reads.
fn computed(item: &Item, mappings: &Mappings) -> Result<Option<Computed>, SqlError> {
    let Item::Expression(expression) = item else {
        return Ok(None);
    };
    Computed::new(&expression.expr, mappings, Dialect::Sql).map(Some)
}

/// The type of the field `name`, of the ones the SQL plugin knows: the id and the index of a document, but no other
/// metadata.
pub(super) fn field_kind(name: &str, mappings: &Mappings) -> Result<FieldType, SqlError> {
    known(name, mappings)
        .filter(|_| name != fields::SEQ_NO)
        .cloned()
        .ok_or_else(|| SqlError::unknown_field(name))
}

/// The top-level fields of an index with `mappings` in the order that `*` shows them: the plugin copies its map of them.
#[must_use]
pub fn every(mappings: &Mappings) -> Vec<String> {
    let mut names: Vec<String> = mappings.properties.keys().cloned().collect();
    names.sort();
    java_hash::in_copy_order(&mut names, String::as_str);
    names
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
    columns
        .iter()
        .map(|column| match &column.computed {
            Some(computed) => computed.value(source, context),
            None => Ok(column.read(source)),
        })
        .collect()
}

/// The value at the dotted `path` of `source`, as [`value_at`] has it, and of several objects on the way in the first.
#[must_use]
pub fn first_at<'a>(source: &'a Value, path: &str) -> Option<&'a Value> {
    let source = first(source);
    if let Some(found) = source.get(path) {
        return Some(found);
    }
    let (head, rest) = path.split_once('.')?;
    first_at(source.get(head)?, rest)
}

/// Of several values the first, which stands for them where one is needed.
#[must_use]
pub fn first(value: &Value) -> &Value {
    match value {
        Value::Array(items) => items.first().map_or(&Value::Null, first),
        value => value,
    }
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
    let is_point = matches!(kind, Kind::Field(FieldType::GeoPoint)) && is_position(value);
    let is_list = value.is_array() && !matches!(kind, Kind::Parts) && !is_point;
    let value = if is_list && !limits::node().shows_lists {
        first(value)
    } else {
        value
    };
    match kind {
        Kind::Field(kind) => field_cell(kind, value),
        Kind::Parts if value.is_object() => json!([value]),
        _ if value.as_array().is_some_and(Vec::is_empty) => Value::Null,
        _ => value.clone(),
    }
}

/// Whether `value` is a point as a list of its numbers.
fn is_position(value: &Value) -> bool {
    value.get(0).is_some_and(Value::is_number)
}

/// A source value of a field of the type `kind`, as a column shows it. Several numbers or texts stay as they were
/// written.
pub fn field_cell(kind: &FieldType, value: &Value) -> Value {
    if let Value::Array(items) = value {
        match kind {
            _ if items.is_empty() => return Value::Null,
            FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::GeoPoint
                if !(matches!(kind, FieldType::GeoPoint) && is_position(value)) =>
            {
                return items.iter().map(|item| field_cell(kind, item)).collect();
            }
            FieldType::Date(_) | FieldType::DateNanos(_) | FieldType::GeoPoint => {}
            _ => return value.clone(),
        }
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
        FieldType::Keyword
        | FieldType::Text(_)
        | FieldType::Ip
        | FieldType::Binary(_)
        | FieldType::Hll(_) => match value {
            Value::String(_) | Value::Null | Value::Object(_) => value.clone(),
            other => other.to_string().into(),
        },
        FieldType::Boolean
        | FieldType::Object(_)
        | FieldType::FlatObject
        | FieldType::RankFeature
        | FieldType::RankFeatures
        | FieldType::SparseVector
        | FieldType::Percolator
        | FieldType::GeoShape(_)
        | FieldType::XyPoint
        | FieldType::XyShape(_)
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
