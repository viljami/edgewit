//! Variables in `config.yml`, so that it holds no secret itself: `${env.NAME}` and, for a value in base64,
//! `${envbase64.NAME}`, each with `:-` and a default if it may be unset, as the security plugin reads them.

use std::cell::RefCell;

use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::Value;

/// Reads environment variables, or a test's.
pub type Variables<'a> = &'a dyn Fn(&str) -> Option<String>;

/// The values that variables had while a configuration was read.
#[derive(Default)]
pub struct Told(RefCell<Vec<(String, String)>>);

impl Told {
    /// What `read` makes with `variables`. A refusal names the variables instead of telling their values.
    pub fn while_reading<T>(
        &self,
        variables: Variables<'_>,
        read: impl FnOnce(Variables<'_>) -> Result<T, String>,
    ) -> Result<T, String> {
        let told = read(&|name| {
            let value = variables(name)?;
            self.0.borrow_mut().push((name.to_owned(), value.clone()));
            Some(value)
        });
        told.map_err(|why| {
            let told = self.0.borrow();
            told.iter().fold(why, |why, (name, value)| {
                let decoded = decoded(value).unwrap_or_default();
                let forms = [value.escape_debug().to_string(), value.clone(), decoded];
                let forms = forms.iter().filter(|form| !form.is_empty());
                forms.fold(why, |why, form| why.replace(form, &format!("${{{name}}}")))
            })
        })
    }
}

/// The text that `value` is in base64.
fn decoded(value: &str) -> Option<String> {
    let bytes = STANDARD.decode(value.trim()).ok()?;
    String::from_utf8(bytes).ok()
}

/// Fills the variables in every text of `value`.
///
/// # Errors
///
/// A variable that is not set and has no default, or is not base64 where it should be. It names the variable only.
pub fn fill(value: &mut Value, variables: Variables<'_>) -> Result<(), String> {
    match value {
        Value::String(text) => {
            if text.contains("${env") {
                *text = filled(text, variables)?;
            }
            Ok(())
        }
        Value::Array(values) => values
            .iter_mut()
            .try_for_each(|value| fill(value, variables)),
        Value::Object(values) => values
            .values_mut()
            .try_for_each(|value| fill(value, variables)),
        Value::Null | Value::Bool(_) | Value::Number(_) => Ok(()),
    }
}

fn filled(text: &str, variables: Variables<'_>) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("${env") {
        out.push_str(&rest[..at]);
        let inside = &rest[at + 2..];
        let end = inside
            .find('}')
            .ok_or("a variable (${env.NAME}) has no closing brace")?;
        let (kind, named) = inside[..end].split_once('.').unwrap_or_default();
        let (name, default) = match named.split_once(":-") {
            Some((name, default)) => (name, Some(default)),
            None => (named, None),
        };
        let value = variables(name)
            .or_else(|| default.map(str::to_owned))
            .ok_or_else(|| format!("the environment variable {name} is not set"))?;
        match kind {
            "env" => out.push_str(&value),
            "envbase64" => out.push_str(
                &decoded(&value)
                    .ok_or_else(|| format!("the environment variable {name} is not base64"))?,
            ),
            _ => return Err(format!("${{{kind}.…}} is not supported: use ${{env.NAME}}")),
        }
        rest = &inside[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

#[cfg(test)]
mod tests;
