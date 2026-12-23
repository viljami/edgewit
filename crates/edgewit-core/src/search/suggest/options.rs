//! How a suggester reads its options.

use crate::{
    error::IndexError,
    json_tree::{Field, Kind, Node},
    search::{compile, rescore},
};

/// How many texts a suggestion has when it does not say.
const SIZE: usize = 5;

/// What every suggester has: the field whose words it suggests, how it splits the text, and how many it suggests.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Shape {
    pub field: String,
    pub analyzer: Option<String>,
    size: Option<usize>,
    shard_size: Option<i64>,
}

impl Shape {
    /// Reads `field` when it is one of these options.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a size below 1.
    pub fn read(&mut self, field: &Field) -> Result<bool, IndexError> {
        match field.name.as_str() {
            "field" => self.field = text(&field.value),
            "analyzer" => self.analyzer = Some(text(&field.value)),
            "size" => {
                let size = usize::try_from(whole(field)?).ok().filter(|size| *size > 0);
                let refused = || IndexError::illegal_argument("size must be positive");
                self.size = Some(size.ok_or_else(refused)?);
            }
            "shard_size" => self.shard_size = Some(whole(field)?),
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// This shape, once all of `params` are read.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` when none of them names the field, and its `illegal_argument_exception` for an
    /// empty name.
    pub fn whole(self, params: &[Field]) -> Result<Self, IndexError> {
        if !params.iter().any(|param| param.name == "field") {
            return Err(IndexError::parse(
                "the required field option [field] is missing",
            ));
        }
        if self.field.is_empty() {
            return Err(IndexError::illegal_argument(
                "suggestion field name is empty",
            ));
        }
        Ok(self)
    }

    /// How many texts the answer has.
    pub fn size(&self) -> usize {
        self.size.unwrap_or(SIZE)
    }

    /// How many texts a shard gives.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for less than one.
    pub fn per_shard(&self) -> Result<usize, IndexError> {
        let Some(given) = self.shard_size else {
            return Ok(self.size().max(SIZE));
        };
        usize::try_from(given)
            .ok()
            .filter(|given| *given > 0)
            .ok_or_else(|| {
                IndexError::illegal_argument(format!("ShardSize must be positive but was: {given}"))
            })
    }
}

/// Whether `node` is a text, a number or a boolean.
pub fn is_value(node: &Node) -> bool {
    !matches!(node.kind, Kind::Null | Kind::Array(_) | Kind::Object(_))
}

/// A value as its text.
pub fn text(node: &Node) -> String {
    compile::text(&node.to_value())
}

/// A whole number: a fraction is cut off, and a text may hold it.
pub fn whole(field: &Field) -> Result<i64, IndexError> {
    rescore::whole(field)
}

/// A number, which a text may hold.
pub fn float(field: &Field) -> Result<f32, IndexError> {
    number(&field.value)
}

/// [`float`] in twice the precision.
pub fn double(field: &Field) -> Result<f64, IndexError> {
    number(&field.value)
}

fn number<T: std::str::FromStr>(node: &Node) -> Result<T, IndexError> {
    let text = text(node);
    let number = text.trim().parse();
    number.map_err(|_| IndexError::number_format(&text))
}
