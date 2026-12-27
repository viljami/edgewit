//! The `flags` of a `simple_query_string`: which of its operators are read.

use num_traits::AsPrimitive;

use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
    search::full_text::text,
};

/// A set of operators, a bit for each, as Lucene numbers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flags(u16);

impl Flags {
    pub const NONE: Self = Self(0);
    pub const ALL: Self = Self(0x3ff);
    pub const AND: Self = Self(1);
    pub const NOT: Self = Self(1 << 1);
    pub const OR: Self = Self(1 << 2);
    pub const PREFIX: Self = Self(1 << 3);
    pub const PHRASE: Self = Self(1 << 4);
    /// Parentheses.
    pub const PRECEDENCE: Self = Self(1 << 5);
    pub const ESCAPE: Self = Self(1 << 6);
    pub const WHITESPACE: Self = Self(1 << 7);
    pub const FUZZY: Self = Self(1 << 8);
    /// The `~2` of a phrase.
    pub const NEAR: Self = Self(1 << 9);

    #[must_use]
    pub fn has(self, flag: Self) -> bool {
        self.0 & flag.0 != 0
    }

    #[must_use]
    pub fn with(self, flag: Self) -> Self {
        Self(self.0 | flag.0)
    }

    /// Reads names with `|` between them, or the number Lucene gives them; a negative one, and no name, is every flag.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a name it does not have.
    pub fn parse(node: &Node) -> Result<Self, IndexError> {
        if let Kind::Number(number) = &node.kind {
            let bits = number.as_i64().unwrap_or_else(|| {
                let bits = number.as_f64().unwrap_or_default();
                bits.as_()
            });
            let bits = u16::try_from(bits & i64::from(Self::ALL.0)).unwrap_or(0);
            return Ok(Self(bits));
        }
        let names = text(node);
        if names.is_empty() {
            return Ok(Self::ALL);
        }
        let mut flags = Self::NONE;
        for name in names.split('|').filter(|name| !name.is_empty()) {
            let flag = match name.to_uppercase().as_str() {
                "ALL" => return Ok(Self::ALL),
                "NONE" => return Ok(Self::NONE),
                "AND" => Self::AND,
                "NOT" => Self::NOT,
                "OR" => Self::OR,
                "PREFIX" => Self::PREFIX,
                "PHRASE" => Self::PHRASE,
                "PRECEDENCE" => Self::PRECEDENCE,
                "ESCAPE" => Self::ESCAPE,
                "WHITESPACE" => Self::WHITESPACE,
                "FUZZY" => Self::FUZZY,
                "NEAR" | "SLOP" => Self::NEAR,
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "Unknown simple_query_string flag [{name}]"
                    ))
                    .read_at(node.pos));
                }
            };
            flags = flags.with(flag);
        }
        Ok(flags)
    }
}
