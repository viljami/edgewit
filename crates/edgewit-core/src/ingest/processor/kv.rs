//! `kv`: splits a string field into `key=value` pairs at Java regular expressions (`field_split`, then
//! `value_split`), and sets each key, under `target_field` and after `prefix`; a key found twice gets a list.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/kv/>

use std::sync::LazyLock;

use fancy_regex::Regex;
use serde_json::Value;

use super::{Env, Flow, Step, case::not_a_string, list::java_split};
use crate::{
    error::IndexError,
    ingest::{config::Config, document::Document, mustache::Template},
};

static BRACKETS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(^[\(\[<"'])|([\]\)>"']$)"#)
        .unwrap_or_else(|_| unreachable!("a fixed pattern compiles"))
});

#[derive(Debug)]
struct Kv {
    field: Template,
    target: Option<Template>,
    field_split: Regex,
    value_split: Regex,
    value_split_text: String,
    include: Option<Vec<String>>,
    exclude: Option<Vec<String>>,
    prefix: String,
    trim_key: Option<Regex>,
    trim_value: Option<Regex>,
    strip_brackets: bool,
    ignore_missing: bool,
}

/// Parses `kv`: `field`, `field_split`, `value_split`, `target_field`, `include_keys`, `exclude_keys`, `prefix`,
/// `trim_key`, `trim_value`, `strip_brackets`, `ignore_missing`.
///
/// # Errors
///
/// OpenSearch's `parse_exception` for missing options, and for expressions that do not compile.
pub fn parse(config: &mut Config) -> Result<Box<dyn Step>, IndexError> {
    let field = config.template("field")?;
    let target = config.opt_template("target_field")?;
    let field_split = config.string("field_split")?;
    let value_split_text = config.string("value_split")?;
    let include = config.opt_list("include_keys")?;
    let exclude = config.opt_list("exclude_keys")?;
    let prefix = config.opt_string("prefix")?.unwrap_or_default();
    let trim = |config: &mut Config, name: &str| -> Result<Option<Regex>, IndexError> {
        config
            .opt_string(name)?
            .map(|chars| compile(config, name, &format!("(^([{chars}]+))|([{chars}]+$)")))
            .transpose()
    };
    let trim_key = trim(config, "trim_key")?;
    let trim_value = trim(config, "trim_value")?;
    Ok(Box::new(Kv {
        field,
        target,
        field_split: compile(config, "field_split", &field_split)?,
        value_split: compile(config, "value_split", &value_split_text)?,
        value_split_text,
        include,
        exclude,
        prefix,
        trim_key,
        trim_value,
        strip_brackets: config.boolean("strip_brackets", false)?,
        ignore_missing: config.boolean("ignore_missing", false)?,
    }))
}

fn compile(config: &Config, name: &str, pattern: &str) -> Result<Regex, IndexError> {
    Regex::new(pattern).map_err(|error| {
        config.error(
            Some(name),
            format!("[{name}] Invalid regex pattern. {error}"),
        )
    })
}

fn remove(pattern: Option<&Regex>, text: String) -> Result<String, IndexError> {
    let Some(pattern) = pattern else {
        return Ok(text);
    };
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    for found in pattern.find_iter(&text) {
        let found = found.map_err(|error| IndexError::illegal_argument(error.to_string()))?;
        out.push_str(&text[last..found.start()]);
        last = found.end();
    }
    out.push_str(&text[last..]);
    Ok(out)
}

impl Step for Kv {
    fn run(&self, doc: &mut Document, _env: &mut Env<'_>) -> Result<Flow, IndexError> {
        let field = self.field.render(doc);
        let text = match doc.get(&field) {
            Err(_) | Ok(Value::Null) if self.ignore_missing => return Ok(Flow::Continue),
            Ok(Value::Null) => {
                return Err(IndexError::illegal_argument(format!(
                    "field [{field}] is null, cannot extract key-value pairs. "
                )));
            }
            Ok(Value::String(text)) => text.clone(),
            Ok(other) => return Err(not_a_string(&field, other)),
            Err(error) => return Err(error),
        };
        let path = match &self.target {
            Some(target) => format!("{}.{}", target.render(doc), self.prefix),
            None => self.prefix.clone(),
        };
        for part in java_split(&self.field_split, &text, None, false)? {
            let pair = java_split(&self.value_split, &part, Some(2), true)?;
            let [key, value] = pair.as_slice() else {
                return Err(IndexError::illegal_argument(format!(
                    "field [{field}] does not contain value_split [{}]",
                    self.value_split_text
                )));
            };
            let key = remove(self.trim_key.as_ref(), key.clone())?;
            let wanted = self.include.as_ref().is_none_or(|keys| keys.contains(&key))
                && self
                    .exclude
                    .as_ref()
                    .is_none_or(|keys| !keys.contains(&key));
            if !wanted {
                continue;
            }
            let brackets = self.strip_brackets.then_some(&*BRACKETS);
            let value = remove(self.trim_value.as_ref(), remove(brackets, value.clone())?)?;
            let target = format!("{path}{key}");
            if doc.has(&target) {
                doc.append(&target, Value::String(value), true)?;
            } else {
                doc.set(&target, Value::String(value))?;
            }
        }
        Ok(Flow::Continue)
    }
}

#[cfg(test)]
mod tests;
