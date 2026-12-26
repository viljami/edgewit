//! How far a fuzzy term may be from the terms it finds, how many it finds and how they are scored.
//! <https://docs.opensearch.org/3.10/query-dsl/term/fuzzy/>

use super::super::{
    full_text::{flag, text, whole},
    rewrite::Method,
};
use crate::{
    error::IndexError,
    json_tree::{Kind, Node},
};

const NO_BOUNDS: &str = "failed to find low and high distance values";

/// How far a term may be: `AUTO` (by the term's length) or a number of edits.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fuzziness {
    /// No edit below `low` characters, one below `high`, else two.
    Auto(u32, u32),
    Edits(f32),
}

impl Default for Fuzziness {
    fn default() -> Self {
        Self::Auto(3, 6)
    }
}

impl Fuzziness {
    /// Reads `AUTO`, `AUTO:low,high` or a number.
    ///
    /// # Errors
    ///
    /// OpenSearch's, by what is wrong: the lengths of `AUTO:low,high`, their order, or the whole value.
    pub fn parse(text: &str) -> Result<Self, IndexError> {
        if text.eq_ignore_ascii_case("AUTO") {
            return Ok(Self::default());
        }
        if let Some((name, bounds)) = text.split_once(':')
            && name.eq_ignore_ascii_case("AUTO")
        {
            return Self::auto(text, bounds);
        }
        match text.trim().parse::<f32>() {
            Ok(edits) if edits >= 0.0 => Ok(Self::Edits(edits)),
            _ => Err(IndexError::illegal_argument(format!(
                "Invalid fuzziness value: {text}"
            ))),
        }
    }

    /// The `low,high` of `text`.
    fn auto(text: &str, bounds: &str) -> Result<Self, IndexError> {
        let bounds: Vec<&str> = bounds.split(',').collect();
        let &[low, high] = bounds.as_slice() else {
            return Err(IndexError::parse(NO_BOUNDS));
        };
        if high.is_empty() {
            return Err(IndexError::parse(NO_BOUNDS));
        }
        let length = |bound: &str| {
            bound.parse::<i32>().map_err(|_| {
                IndexError::parse(format!("failed to parse [{text}] as a \"auto:int,int\""))
                    .with_caused_by(IndexError::number_format(bound))
            })
        };
        match (u32::try_from(length(low)?), u32::try_from(length(high)?)) {
            (Ok(low), Ok(high)) if low <= high => Ok(Self::Auto(low, high)),
            _ => Err(IndexError::illegal_argument(
                "fuzziness wrongly configured, must be: lowDistance > 0, highDistance > 0 and lowDistance <= \
                 highDistance ",
            )),
        }
    }

    /// The edits allowed for `term`: at most 2, as OpenSearch's `asDistance` gives them.
    #[must_use]
    pub fn distance(self, term: &str) -> usize {
        match self {
            Self::Auto(low, high) => {
                let length = term.chars().count();
                if length < usize::try_from(low).unwrap_or(usize::MAX) {
                    0
                } else if length < usize::try_from(high).unwrap_or(usize::MAX) {
                    1
                } else {
                    2
                }
            }
            Self::Edits(edits) if edits >= 2.0 => 2,
            Self::Edits(edits) if edits >= 1.0 => 1,
            Self::Edits(_) => 0,
        }
    }
}

/// The options a fuzzy term is expanded with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub fuzziness: Fuzziness,
    pub prefix_length: i64,
    pub max_expansions: i64,
    pub transpositions: bool,
    /// `rewrite`, or `fuzzy_rewrite`.
    pub rewrite: Option<Method>,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fuzziness: Fuzziness::default(),
            prefix_length: 0,
            max_expansions: 50,
            transpositions: true,
            rewrite: None,
        }
    }
}

impl Options {
    /// Reads one of the options' parameters, named as `fuzzy` names them; `false` for any other name.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a value that is not what the parameter takes.
    pub fn set(&mut self, query: &str, name: &str, node: &Node) -> Result<bool, IndexError> {
        match name {
            "fuzziness" if matches!(node.kind, Kind::Bool(_)) => {
                return Err(IndexError::illegal_argument(
                    "Can't parse fuzziness on token: [VALUE_BOOLEAN]",
                )
                .read_at(node.pos));
            }
            "fuzziness" => {
                self.fuzziness =
                    Fuzziness::parse(&text(node)).map_err(|error| error.read_at(node.pos))?;
            }
            "prefix_length" => self.prefix_length = whole(query, name, node)?,
            "max_expansions" => self.max_expansions = whole(query, name, node)?,
            "transpositions" => self.transpositions = flag(node)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// How its terms are scored: Lucene's `top_terms_blended_freqs_N` with `max_expansions` terms, unless given.
    pub(super) fn method(&self, max_expansions: u32) -> Method {
        self.rewrite.unwrap_or(Method::TopBlended(max_expansions))
    }
}
