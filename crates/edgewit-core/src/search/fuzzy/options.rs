//! How far a fuzzy term may be from the terms it finds, how many it finds and how they score.
//! <https://docs.opensearch.org/3.10/query-dsl/term/fuzzy/>

use super::super::{
    full_text::{text, whole},
    limits,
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

/// How the matching terms are scored.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Rewrite {
    /// Lucene's `top_terms_blended_freqs_N`, the default with `max_expansions` terms.
    #[default]
    Blended,
    /// `top_terms_blended_freqs_N`, with `N` terms.
    BlendedTop(usize),
    /// Every matching term, each document scoring the boost.
    Constant,
}

/// The options a fuzzy term is expanded with.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub fuzziness: Fuzziness,
    pub prefix_length: i64,
    pub max_expansions: i64,
    pub transpositions: bool,
    pub rewrite: Rewrite,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            fuzziness: Fuzziness::default(),
            prefix_length: 0,
            max_expansions: 50,
            transpositions: true,
            rewrite: Rewrite::Blended,
        }
    }
}

impl Options {
    /// Reads one of the options' parameters, named as `fuzzy` names them; `false` for any other name.
    ///
    /// # Errors
    ///
    /// OpenSearch's error for a value that is not what the parameter takes, and Edgewit's own for a scoring `rewrite`
    /// it does not have.
    pub fn set(&mut self, query: &str, name: &str, node: &Node) -> Result<bool, IndexError> {
        match name {
            "fuzziness" if matches!(node.kind, Kind::Bool(_)) => {
                return Err(IndexError::illegal_argument(
                    "Can't parse fuzziness on token: [VALUE_BOOLEAN]",
                ));
            }
            "fuzziness" => self.fuzziness = Fuzziness::parse(&text(node))?,
            "prefix_length" => self.prefix_length = whole(query, name, node)?,
            "max_expansions" => self.max_expansions = whole(query, name, node)?,
            "transpositions" => {
                self.transpositions = match text(node).as_str() {
                    "true" => true,
                    "false" => false,
                    other => {
                        return Err(IndexError::illegal_argument(format!(
                            "Failed to parse value [{other}] as only [true] or [false] are allowed."
                        )));
                    }
                };
            }
            "rewrite" => self.rewrite(query, node)?,
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// The most terms a fuzzy term becomes, at most as many as a `bool` may hold; `None` for all of them, which count as
    /// one clause.
    pub(super) fn terms(&self, max_expansions: usize) -> Option<usize> {
        let size = match self.rewrite {
            Rewrite::Blended => max_expansions,
            Rewrite::BlendedTop(size) => size,
            Rewrite::Constant => return None,
        };
        Some(size.min(limits::max_clauses()))
    }

    /// Reads `rewrite` (or `fuzzy_rewrite`): the constant-score methods and `top_terms_blended_freqs_N`.
    ///
    /// # Errors
    ///
    /// Edgewit's own `parsing_exception` for the other scoring methods.
    pub fn rewrite(&mut self, query: &str, node: &Node) -> Result<(), IndexError> {
        let name = text(node);
        self.rewrite = match name.as_str() {
            "constant_score" | "constant_score_boolean" | "constant_score_blended" => {
                Rewrite::Constant
            }
            other => match other
                .strip_prefix("top_terms_blended_freqs_")
                .and_then(|size| size.parse().ok())
            {
                Some(size) => Rewrite::BlendedTop(size),
                None => {
                    return Err(IndexError::parsing(
                        format!("[{query}] query rewrite [{other}] is not supported by Edgewit"),
                        node.pos,
                    ));
                }
            },
        };
        Ok(())
    }
}
