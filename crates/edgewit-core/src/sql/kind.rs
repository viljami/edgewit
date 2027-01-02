//! The types of SQL's and PPL's columns and expressions (ADR 0236): those of an index's fields, and five that only
//! expressions give, `date`, `time`, `interval`, `undefined` (of `NULL`) and `array`.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/datatypes/>

use crate::mapping::{FieldType, Properties};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Field(FieldType),
    Date,
    Time,
    Interval,
    Undefined,
    /// Several values of one type, as `list` and `array` of PPL give them; `Undefined` for those of several types.
    Array(Box<Kind>),
    /// The objects of a `nested` field, and the parts of a text that SQL's `highlight` gives.
    Parts,
    /// Those of several fields, by their names.
    PartsByField,
}

impl From<FieldType> for Kind {
    fn from(kind: FieldType) -> Self {
        Self::Field(kind)
    }
}

impl PartialEq<FieldType> for Kind {
    fn eq(&self, other: &FieldType) -> bool {
        matches!(self, Self::Field(kind) if kind == other)
    }
}

impl Kind {
    /// The type of a date with a time, as `date` fields and `now()` have it.
    pub const TIMESTAMP: Self = Self::Field(FieldType::Date(None));

    /// The type of several values of the type `of`.
    #[must_use]
    pub fn list(of: impl Into<Self>) -> Self {
        Self::Array(Box::new(of.into()))
    }

    /// The type of an object whose fields are not known.
    #[must_use]
    pub fn object() -> Self {
        FieldType::Object(Properties::default()).into()
    }

    /// The type of each value of a list.
    #[must_use]
    pub fn element(&self) -> Self {
        match self {
            Self::Array(of) => (**of).clone(),
            Self::Parts => Self::object(),
            _ => Self::Undefined,
        }
    }

    /// The type as SQL's answers name it.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::Field(FieldType::Date(_) | FieldType::DateNanos(_)) => "timestamp",
            Self::Field(FieldType::Object(_)) | Self::PartsByField => "object",
            Self::Field(FieldType::Knn(_)) | Self::Parts => "nested",
            Self::Field(other) => other.name(),
            Self::Date => "date",
            Self::Time => "time",
            Self::Interval => "interval",
            Self::Undefined => "undefined",
            Self::Array(_) => "array",
        }
    }

    /// The type as the plugin's errors and its functions' signatures name it.
    #[must_use]
    pub fn core(&self) -> &'static str {
        let field = match self {
            Self::Field(field) => field,
            Self::Date => return "DATE",
            Self::Time => return "TIME",
            Self::Interval => return "INTERVAL",
            Self::Undefined => return "UNDEFINED",
            Self::Array(_) | Self::Parts => return "ARRAY",
            Self::PartsByField => return "STRUCT",
        };
        match field.main() {
            FieldType::Keyword | FieldType::Text(_) => "STRING",
            FieldType::Long => "LONG",
            FieldType::UnsignedLong => "UNSIGNED_LONG",
            FieldType::Integer => "INTEGER",
            FieldType::Short => "SHORT",
            FieldType::Byte => "BYTE",
            FieldType::Double | FieldType::ScaledFloat(_) => "DOUBLE",
            FieldType::Float | FieldType::HalfFloat => "FLOAT",
            FieldType::Boolean => "BOOLEAN",
            FieldType::Date(_) | FieldType::DateNanos(_) => "TIMESTAMP",
            FieldType::Ip => "IP",
            FieldType::GeoPoint => "GEO_POINT",
            FieldType::GeoShape(_) => "GEO_SHAPE",
            FieldType::XyPoint => "XY_POINT",
            FieldType::XyShape(_) => "XY_SHAPE",
            FieldType::Object(_) | FieldType::FlatObject => "STRUCT",
            FieldType::Binary(_) => "BINARY",
            FieldType::Knn(_) => "ARRAY",
            FieldType::Alias(_) => "ALIAS",
            _ => "UNKNOWN",
        }
    }

    /// A number type's place from `byte` (0) to `double` (5), or `None` for no number.
    #[must_use]
    pub fn rank(&self) -> Option<usize> {
        NUMBERS.iter().position(|name| *name == self.core())
    }

    #[must_use]
    pub fn is_whole(&self) -> bool {
        self.rank().is_some_and(|rank| rank <= 3)
    }

    #[must_use]
    pub fn is_string(&self) -> bool {
        self.core() == "STRING"
    }

    /// Whether the type is a date, a time or both.
    #[must_use]
    pub fn is_temporal(&self) -> bool {
        matches!(self.core(), "DATE" | "TIME" | "TIMESTAMP")
    }

    /// The type a signature names, for the values an argument of another type is turned into.
    #[must_use]
    pub fn of_core(name: &str) -> Option<Self> {
        Some(match name {
            "BYTE" => FieldType::Byte.into(),
            "SHORT" => FieldType::Short.into(),
            "INTEGER" => FieldType::Integer.into(),
            "LONG" => FieldType::Long.into(),
            "FLOAT" => FieldType::Float.into(),
            "DOUBLE" => FieldType::Double.into(),
            "STRING" => FieldType::Keyword.into(),
            "BOOLEAN" => FieldType::Boolean.into(),
            "IP" => FieldType::Ip.into(),
            "DATE" => Self::Date,
            "TIME" => Self::Time,
            "TIMESTAMP" => Self::TIMESTAMP,
            "INTERVAL" => Self::Interval,
            _ => return None,
        })
    }
}

const NUMBERS: [&str; 6] = ["BYTE", "SHORT", "INTEGER", "LONG", "FLOAT", "DOUBLE"];

/// How far a value of the type `from` is from one of the type `to`, both by their core names: 0 for the same type,
/// `None` where no value of one stands for the other. A number stands for a wider one, a string for a date, a time, a
/// boolean or an address, a date or a time for a timestamp, and `NULL` for anything. `ANY` takes every type, and `WHOLE`,
/// which the errors call `INTEGER`, every whole number.
#[must_use]
pub fn distance(from: &str, to: &str) -> Option<usize> {
    if from == to || from == "UNDEFINED" || to == "ANY" {
        return Some(0);
    }
    let rank = |name: &str| NUMBERS.iter().position(|number| *number == name);
    if to == "WHOLE" {
        return rank(from).filter(|rank| *rank <= 3).map(|_| 0);
    }
    if let (Some(from), Some(to)) = (rank(from), rank(to)) {
        return to.checked_sub(from);
    }
    let stands = matches!(
        (from, to),
        ("STRING", "DATE" | "TIME" | "TIMESTAMP" | "BOOLEAN" | "IP")
            | ("DATE" | "TIME", "TIMESTAMP")
    );
    stands.then_some(1)
}

#[cfg(test)]
mod tests;
