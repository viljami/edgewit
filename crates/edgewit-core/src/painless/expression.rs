//! Scripts in the language `expression` (ADR 0499), formulas of which `edgewit-expression` knows the words.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use std::sync::Arc;

use edgewit_expression::{Cause, Expression, Unread};
use edgewit_painless::Script;
use serde_json::json;

use super::{Definition, For, counts};
use crate::{
    error::{ErrorKind, IndexError, Thrown},
    geo,
};

/// The language, as requests name it.
pub const EXPRESSION: &str = "expression";

/// What its scripts are for, besides which there is painless alone.
pub const CONTEXTS: [For; 8] = [
    For::BucketSelector,
    For::Values,
    For::BucketScript,
    For::Field,
    For::Filter,
    For::NumberSort,
    For::Score,
    For::TermsSet,
];

/// A script that can run, in its language.
#[derive(Debug, Clone)]
pub(crate) enum Made {
    Painless(Arc<Script>),
    Expression(Arc<Expression>),
}

impl Definition {
    /// The script, ready to run for `context`.
    ///
    /// # Errors
    ///
    /// Those of [`Self::ready`] and [`expression`].
    pub(crate) fn made(&self, context: For) -> Result<Made, IndexError> {
        if self.lang == EXPRESSION && CONTEXTS.contains(&context) {
            let read = expression(self.text()?.0)?;
            counts::compiled(context);
            return Ok(Made::Expression(Arc::new(read)));
        }
        self.ready(context).map(Made::Painless)
    }
}

/// Reads the script `source`.
///
/// # Errors
///
/// 400 `script_exception` for what Lucene cannot read, and `number_format_exception` for a number that is too large.
pub fn expression(source: &str) -> Result<Expression, IndexError> {
    Expression::new(source, geo::metres).map_err(|unread| {
        let Unread { why, at, cause } = unread;
        let class = match cause {
            Cause::Number => return IndexError::of(ErrorKind::NumberFormatException, why),
            Cause::Lexer => Some("LexerNoViableAltException"),
            Cause::Parser => Some("NoViableAltException"),
            Cause::None => None,
        };
        let mut why = IndexError::parse(why);
        if let Some(class) = class {
            why = why.with_caused_by(IndexError::of(ErrorKind::Thrown(Thrown::of(class)), ""));
        }
        failed("compile error", source, (source, at), why)
    })
}

/// The `script_exception` of the script `source`, with what is wrong in it: `part`, and there the character `at`.
pub(crate) fn failed(
    what: &str,
    source: &str,
    (part, at): (&str, usize),
    why: IndexError,
) -> IndexError {
    let stack = json!([part, format!("{}^---- HERE", " ".repeat(at))]);
    IndexError::of(ErrorKind::ScriptException, what)
        .with_metadata("script_stack", stack.to_string())
        .with_metadata("script", source)
        .with_metadata("lang", EXPRESSION)
        .with_caused_by(why)
}
