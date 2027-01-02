//! What a query asks a data source in its own language (ADR 0513).

use edgewit_datasource::promql::Range;
use serde_json::Value;

use crate::{
    ppl::{illegal, refused},
    sql::SqlError,
};

/// `prom.query_range('up', 1, 2, '14s')`, or the same with `query='up'` and its like.
#[derive(Debug, Clone, PartialEq)]
pub struct Outside {
    pub source: String,
    pub function: String,
    /// The arguments, each with its name where it is given by that.
    pub arguments: Vec<(Option<String>, Value)>,
}

/// What a Prometheus server is asked in its own language.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Own {
    Range(Range),
    Exemplars { query: String, start: i64, end: i64 },
}

const RANGE: [&str; 4] = ["query", "starttime", "endtime", "step"];

impl Outside {
    /// The arguments in the order of `names`.
    fn ordered(&self, names: &[&str]) -> Result<Vec<&Value>, SqlError> {
        let wrong = |details: String| refused("SemanticCheckException", details);
        let has_name = |(name, _): &(Option<String>, Value)| name.is_some();
        if self.arguments.iter().any(has_name) && !self.arguments.iter().all(has_name) {
            return Err(wrong(
                "Arguments should be either passed by name or position".to_owned(),
            ));
        }
        let value = |at: usize, name: &str| {
            let mut arguments = self.arguments.iter().enumerate();
            let found = arguments.find(|(place, (own, _))| match own {
                Some(own) => own.eq_ignore_ascii_case(name),
                None => *place == at,
            });
            found.map(|(_, (_, value))| value)
        };
        let found: Vec<Option<&Value>> = names
            .iter()
            .enumerate()
            .map(|(at, name)| value(at, name))
            .collect();
        let missing = names
            .iter()
            .zip(&found)
            .filter(|(_, value)| value.is_none());
        let missing: Vec<&str> = missing.map(|(name, _)| *name).collect();
        if !missing.is_empty() {
            return Err(wrong(format!("Missing arguments:[{}]", missing.join(","))));
        }
        if self.arguments.len() > names.len() {
            return Err(wrong(format!(
                "{} takes the arguments [{}]",
                self.function,
                names.join(",")
            )));
        }
        Ok(found.into_iter().flatten().collect())
    }

    /// What it asks.
    ///
    /// # Errors
    ///
    /// A function that no data source has, and arguments that are missing or of another type.
    pub fn asked(&self) -> Result<Own, SqlError> {
        let text = |value: &Value| match value {
            Value::String(text) => Ok(text.clone()),
            other => Err(illegal(format!("[{other}] must be a text"))),
        };
        let seconds = |value: &Value| {
            let why = || illegal(format!("[{value}] must be a whole number of seconds"));
            value.as_i64().ok_or_else(why)
        };
        match self.function.to_ascii_lowercase().as_str() {
            "query_range" => {
                let given = self.ordered(&RANGE)?;
                let step = match given[3] {
                    Value::Number(step) => step.to_string(),
                    step => text(step)?,
                };
                Ok(Own::Range(Range {
                    query: text(given[0])?,
                    start: seconds(given[1])?,
                    end: seconds(given[2])?,
                    step,
                }))
            }
            "query_exemplars" => {
                let given = self.ordered(&RANGE[..3])?;
                Ok(Own::Exemplars {
                    query: text(given[0])?,
                    start: seconds(given[1])?,
                    end: seconds(given[2])?,
                })
            }
            _ => Err(refused(
                "ExpressionEvaluationException",
                format!("unsupported function name: {}", self.function),
            )),
        }
    }
}

#[cfg(test)]
mod tests;
