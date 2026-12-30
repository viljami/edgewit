//! Lucene's expressions, which OpenSearch takes as scripts in the language `expression`: formulas such as
//! `doc['price'].value * factor + ln(_score)`, where everything is a number.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>
//! <https://github.com/apache/lucene/tree/releases/lucene/10.6.0/lucene/expressions/src/java/org/apache/lucene/expressions/js>
#![forbid(unsafe_code)]

use compile::Compiler;
use run::Code;

mod compile;
mod functions;
mod lexer;
mod parser;
mod run;
pub mod unread;
pub mod variable;

pub use unread::{Cause, Unread};

/// The distance in metres between two places on the globe, each with its latitude and longitude in degrees.
pub type Metres = fn((f64, f64), (f64, f64)) -> f64;

/// An expression that is ready to run.
#[derive(Debug)]
pub struct Expression {
    code: Code,
    variables: Vec<String>,
}

impl Expression {
    /// Reads `source`, whose functions `haversin` and `haversinMeters` are `metres`.
    ///
    /// # Errors
    ///
    /// What is wrong with it, and where.
    pub fn new(source: &str, metres: Metres) -> Result<Self, Unread> {
        let read = parser::parse(source)?;
        let mut compiler = Compiler::new(source, metres);
        let code = compiler.code(&read)?;
        Ok(Self {
            code,
            variables: compiler.variables,
        })
    }

    /// The names that stand for numbers, each once and in the order in which they come, with single quotes and without spaces:
    /// `doc['price'].value`.
    #[must_use]
    pub fn variables(&self) -> &[String] {
        &self.variables
    }

    /// The number that comes out, where `variable` gives that of the name at a place among [`Self::variables`]. It is asked for
    /// those alone that the result needs.
    ///
    /// # Errors
    ///
    /// Those of `variable`.
    pub fn run<E>(&self, variable: &dyn Fn(usize) -> Result<f64, E>) -> Result<f64, E> {
        Ok(self.code.value(variable)?.double())
    }
}

#[cfg(test)]
mod tests;
