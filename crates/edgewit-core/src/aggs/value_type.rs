//! `value_type` (ADR 0292): what an aggregation takes its values for. On a field that the index has it must fit the
//! field, and on one that it does not have it says how `missing` is read.

use super::{
    body::{refused, text},
    request::{Agg, AggKind, Metric},
    values::Typed,
};
use crate::{error::IndexError, json_tree::Field, mapping::DEFAULT_DATE_FORMAT};

/// The groups of OpenSearch's value types that make a difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValueType {
    /// Whole numbers.
    Number,
    Double,
    Unsigned,
    Date,
    Bool,
    Text,
    Ip,
}

impl ValueType {
    /// The one that `field` of an aggregation of type `agg` names.
    ///
    /// # Errors
    ///
    /// OpenSearch's `x_content_parse_exception` for anything else.
    pub fn parse(agg: &str, field: &Field) -> Result<Self, IndexError> {
        let name = text(agg, field)?;
        Self::named(&name).ok_or_else(|| {
            let cause = IndexError::illegal_argument(format!("Unknown value type [{name}]"));
            refused(agg, field, field.value.pos, cause)
        })
    }

    /// The one that `name` stands for.
    #[must_use]
    pub fn named(name: &str) -> Option<Self> {
        Some(match name {
            "double" | "float" => Self::Double,
            "number" | "numeric" | "long" | "integer" | "short" | "byte" => Self::Number,
            "unsigned_long" => Self::Unsigned,
            "date" => Self::Date,
            "boolean" => Self::Bool,
            "string" => Self::Text,
            "ip" => Self::Ip,
            _ => return None,
        })
    }

    /// Its name in errors.
    #[must_use]
    pub const fn name(self) -> &'static str {
        match self {
            Self::Number => "long",
            Self::Double => "double",
            Self::Unsigned => "unsigned_long",
            Self::Date => "date",
            Self::Bool => "boolean",
            Self::Text => "string",
            Self::Ip => "ip",
        }
    }

    /// Whether it stands for text, as an address does.
    #[must_use]
    pub fn is_text(self) -> bool {
        matches!(self, Self::Text | Self::Ip)
    }

    /// What `agg` reads the values of the field at `path` as, which is mapped as a `kind` and would be read as `typed`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a field or an aggregation that it does not fit.
    pub fn on(
        self,
        agg: &Agg,
        (path, kind): (&str, Option<&str>),
        typed: Typed,
    ) -> Result<Typed, IndexError> {
        let Some(kind) = kind else {
            return self.on_nothing(agg);
        };
        let is_number = matches!(
            typed,
            Typed::Integer
                | Typed::Unsigned
                | Typed::Double
                | Typed::Float
                | Typed::Bool
                | Typed::Date(_)
        );
        if !self.is_text() {
            return if is_number {
                Ok(typed)
            } else {
                Err(IndexError::illegal_argument(format!(
                    "Expected numeric type on field [{path}], but got [{kind}]"
                )))
            };
        }
        if !takes_text(agg) {
            return Err(unsupported(
                agg,
                &format!("Field [{path}] of type [{kind}]"),
            ));
        }
        let has_keys = matches!(
            agg.kind,
            AggKind::Terms { .. } | AggKind::RareTerms(_) | AggKind::Significant(_)
        );
        // Any text can stand for a missing one then.
        let is_filled = agg.source.missing.is_some() && !matches!(agg.kind, AggKind::Missing);
        match typed {
            typed if !is_number || !(has_keys || is_filled) => Ok(typed),
            Typed::Integer | Typed::Double | Typed::Float if agg.source.format.is_none() => {
                Ok(Typed::Written)
            }
            // OpenSearch fails on them, without a reason.
            _ => Err(IndexError::illegal_argument(format!(
                "Field [{path}] of type [{kind}] has no text for a [value_type] of text"
            ))),
        }
    }

    /// The same for a field that the index does not have.
    fn on_nothing(self, agg: &Agg) -> Result<Typed, IndexError> {
        if self.is_text() && !takes_text(agg) {
            return Err(unsupported(agg, "unmapped field"));
        }
        if agg.source.missing.is_none() {
            return Ok(Typed::Unmapped);
        }
        Ok(match self {
            Self::Number | Self::Double | Self::Unsigned => Typed::Integer,
            Self::Date => {
                let format = agg.source.format.as_deref();
                Typed::Date(format.unwrap_or(DEFAULT_DATE_FORMAT).to_owned())
            }
            Self::Bool => Typed::Bool,
            Self::Text => Typed::Unmapped,
            Self::Ip => Typed::Ip,
        })
    }
}

/// Whether `agg` works on text.
fn takes_text(agg: &Agg) -> bool {
    matches!(
        agg.kind,
        AggKind::Terms { .. }
            | AggKind::RareTerms(_)
            | AggKind::Significant(_)
            | AggKind::Cardinality { .. }
            | AggKind::Missing
            | AggKind::Sampler(_)
            | AggKind::Metric(Metric::ValueCount)
    )
}

fn unsupported(agg: &Agg, what: &str) -> IndexError {
    let name = agg.kind.name();
    IndexError::illegal_argument(format!("{what} is not supported for aggregation [{name}]"))
}
