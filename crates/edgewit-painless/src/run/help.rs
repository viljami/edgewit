//! Calls what the context of a script brings along, such as the `Processors` of a pipeline.

use super::Run;
use crate::{classes::Done, value::Value};

/// How many bytes one byte of a text may become that is read as JSON: `[],` is a list.
const HELPED: usize = 32;

impl Run<'_> {
    /// What the method `name` of the script's context gives.
    pub(crate) fn help(&mut self, name: &str, of: &[Value]) -> Done {
        for text in of {
            if let Value::Text(text) = text {
                self.grow(text.len().saturating_mul(HELPED))?;
            }
        }
        (self.limits.help)(name, of)
    }
}
