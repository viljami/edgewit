//! The fuzzy parameters of the full-text queries (`fuzziness`, `prefix_length`, `max_expansions`, `fuzzy_transpositions`
//! and `fuzzy_rewrite`), which say how each word of the text finds its terms.
//! <https://docs.opensearch.org/3.10/query-dsl/full-text/match/#fuzziness>

use super::{
    super::{full_text::text, rewrite::Method},
    Options,
};
use crate::{error::IndexError, json_tree::Field};

/// The fuzzy parameters read so far.
#[derive(Debug, Default)]
pub struct Params {
    options: Options,
    /// Whether `fuzziness` was among them: without it the others are checked and mean nothing.
    fuzzy: bool,
    /// `fuzzy_rewrite`, or why it is none.
    rewrite: Option<Result<Method, String>>,
}

impl Params {
    /// Reads `param` when it is one of them; `false` for any other.
    ///
    /// # Errors
    ///
    /// Those of [`Options::set`].
    pub fn set(&mut self, query: &str, param: &Field) -> Result<bool, IndexError> {
        let name = match param.name.as_str() {
            "fuzzy_rewrite" => {
                self.rewrite = Some(Method::parse(&text(&param.value)));
                return Ok(true);
            }
            "fuzzy_transpositions" => "transpositions",
            "fuzziness" => {
                self.fuzzy = true;
                "fuzziness"
            }
            name @ ("prefix_length" | "max_expansions") => name,
            _ => return Ok(false),
        };
        self.options.set(query, name, &param.value)
    }

    /// `max_expansions`, which the last word of a phrase takes without `fuzziness` too.
    #[must_use]
    pub fn max_expansions(&self) -> usize {
        usize::try_from(self.options.max_expansions).unwrap_or(0)
    }

    /// Why `fuzzy_rewrite` is no method, which fails the query with or without `fuzziness`.
    #[must_use]
    pub fn refused(&self) -> Option<String> {
        self.rewrite.as_ref()?.as_ref().err().cloned()
    }

    /// The options each word is searched with, or `None` when `fuzziness` was not given.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a negative `prefix_length` or no `max_expansions`.
    pub fn finish(mut self, query: &str) -> Result<Option<Options>, IndexError> {
        if self.options.prefix_length < 0 {
            return Err(IndexError::illegal_argument(match query {
                "multi_match" => "No negative prefix length allowed.".to_owned(),
                _ => format!("[{query}] requires prefix length to be non-negative."),
            }));
        }
        if self.options.max_expansions <= 0 {
            return Err(IndexError::illegal_argument(match query {
                "multi_match" => "Max expansions must be strictly great than zero.".to_owned(),
                _ => format!("[{query}] requires maxExpansions to be positive."),
            }));
        }
        if !self.fuzzy {
            return Ok(None);
        }
        self.options.rewrite = self.rewrite.and_then(Result::ok);
        Ok(Some(self.options))
    }
}
