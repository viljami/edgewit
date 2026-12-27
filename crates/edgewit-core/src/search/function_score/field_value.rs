//! `field_value_factor`: a number of the document, times a factor, through a function.

use tantivy::{DocId, query::Explanation};

use super::{
    leaf::{Numbers, Values, numeric},
    parse::{double, no_constant},
};
use crate::{
    aggs::render::java_double,
    error::{ErrorKind, IndexError},
    fields,
    json_tree::{Kind, Node},
    moment::Unit,
    search::{
        bm25::f32_of,
        compile::{Context, text},
        describe::java_float,
        query::float,
        uncreated,
    },
};

pub const NAME: &str = "field_value_factor";

#[derive(Debug, Clone, PartialEq)]
pub struct FieldValue {
    pub field: String,
    factor: f32,
    modifier: Modifier,
    missing: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    None,
    Log,
    Log1p,
    Log2p,
    Ln,
    Ln1p,
    Ln2p,
    Square,
    Sqrt,
    Reciprocal,
}

/// Parses `{"field": "likes", "factor": 1.2, "modifier": "sqrt", "missing": 1}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or no `field`, `illegal_argument_exception` for an unknown
/// modifier, and `number_format_exception` for a number that is none.
pub fn parse(body: &Node) -> Result<FieldValue, IndexError> {
    let (mut field, mut factor, mut modifier, mut missing) = (None, 1.0, Modifier::None, None);
    for param in body.fields().unwrap_or_default() {
        let value = param.value.to_value();
        match (param.name.as_str(), &param.value.kind) {
            ("factor", Kind::Array(_) | Kind::Object(_)) => {
                return Err(IndexError::parsing(
                    format!("[{NAME}] field 'factor' does not support lists or objects"),
                    param.value.pos,
                ));
            }
            // OpenSearch passes over other lists and objects.
            (_, Kind::Array(_) | Kind::Object(_) | Kind::Null) | ("_name", _) => {}
            ("field", _) => field = Some(text(&value)),
            ("factor", _) => factor = float(NAME, param)?,
            ("modifier", _) => modifier = Modifier::parse(&text(&value))?,
            ("missing", _) => missing = Some(double(&value)?),
            (name, _) => {
                return Err(IndexError::parsing(
                    format!("{NAME} query does not support [{name}]"),
                    param.value.pos,
                ));
            }
        }
    }
    Ok(FieldValue {
        field: field.ok_or_else(|| {
            IndexError::parsing(format!("[{NAME}] required field 'field' missing"), body.end)
        })?,
        factor,
        modifier,
        missing,
    })
}

impl Modifier {
    fn parse(name: &str) -> Result<Self, IndexError> {
        Ok(match name.to_lowercase().as_str() {
            "none" => Self::None,
            "log" => Self::Log,
            "log1p" => Self::Log1p,
            "log2p" => Self::Log2p,
            "ln" => Self::Ln,
            "ln1p" => Self::Ln1p,
            "ln2p" => Self::Ln2p,
            "square" => Self::Square,
            "sqrt" => Self::Sqrt,
            "reciprocal" => Self::Reciprocal,
            _ => return Err(no_constant("FieldValueFactorFunction.Modifier", name)),
        })
    }

    fn apply(self, n: f64) -> f64 {
        match self {
            Self::None => n,
            Self::Log => n.log10(),
            Self::Log1p => (n + 1.0).log10(),
            Self::Log2p => (n + 2.0).log10(),
            Self::Ln => n.ln(),
            Self::Ln1p => n.ln_1p(),
            Self::Ln2p => (n + 1.0).ln_1p(),
            Self::Square => n.powi(2),
            Self::Sqrt => n.sqrt(),
            Self::Reciprocal => 1.0 / n,
        }
    }

    fn name(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Log => "log",
            Self::Log1p => "log1p",
            Self::Log2p => "log2p",
            Self::Ln => "ln",
            Self::Ln1p => "ln1p",
            Self::Ln2p => "ln2p",
            Self::Square => "square",
            Self::Sqrt => "sqrt",
            Self::Reciprocal => "reciprocal",
        }
    }
}

/// `field_value_factor` on a shard.
#[derive(Debug, Clone)]
pub struct OnShard {
    pub function: FieldValue,
    /// Whether documents have the field, and it may be seen.
    is_mapped: bool,
    /// What the field counts, when it is a date.
    dates: Option<Unit>,
}

impl OnShard {
    pub fn open(&self, values: &Values<'_>) -> tantivy::Result<Option<Numbers>> {
        if self.is_mapped {
            Numbers::open(values, &self.function.field, self.dates)
        } else {
            Ok(Some(Numbers::default()))
        }
    }
}

impl FieldValue {
    /// The function on the shard of `ctx`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `exception` for a field the index does not have, without a `missing`, and `query_shard_exception` for
    /// one without numbers.
    pub fn on(&self, ctx: &Context<'_>) -> Result<OnShard, IndexError> {
        let field = fields::mapped(ctx.mappings, &self.field);
        let is_mapped = field.is_some();
        if is_mapped {
            numeric(ctx, &self.field)?;
        } else if self.missing.is_none() {
            let why = format!(
                "Unable to find a field mapper for field [{}]. No 'missing' value defined.",
                self.field
            );
            let cause = IndexError::of(ErrorKind::RefusedException, why);
            return Err(uncreated::by(ctx, cause));
        }
        Ok(OnShard {
            function: self.clone(),
            is_mapped: is_mapped && !ctx.column(&self.field).is_empty(),
            dates: field.and_then(Unit::of),
        })
    }

    /// What the function gives `doc`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `exception` for a document without a value, and `illegal_argument_exception` for a negative score.
    pub fn score(&self, numbers: &Numbers, doc: DocId) -> Result<f64, IndexError> {
        let least = numbers.of(doc).first().copied();
        let value = least.or(self.missing).ok_or_else(|| {
            IndexError::of(
                ErrorKind::Exception,
                format!("Missing value for field [{}]", self.field),
            )
        })?;
        let score = self.modifier.apply(value * f64::from(self.factor));
        if score < 0.0 {
            let advice = match self.modifier {
                Modifier::Ln => {
                    "; consider using ln1p or ln2p instead of ln to avoid negative scores"
                }
                Modifier::Log => {
                    "; consider using log1p or log2p instead of log to avoid negative scores"
                }
                _ => "",
            };
            return Err(IndexError::illegal_argument(format!(
                "field value function must not produce negative scores, but got: [{}] for field value: [{}]{advice}",
                java_double(score),
                java_double(value)
            )));
        }
        Ok(score)
    }

    /// The function as `_explain` shows it.
    pub fn explain(&self, score: f64, name: &str) -> Explanation {
        let missing = self
            .missing
            .map(|missing| format!("?:{}", java_double(missing)));
        Explanation::new_with_string(
            format!(
                "field value function{name}: {}(doc['{}'].value{} * factor={})",
                self.modifier.name(),
                self.field,
                missing.unwrap_or_default(),
                java_float(self.factor)
            ),
            f32_of(score),
        )
    }
}
