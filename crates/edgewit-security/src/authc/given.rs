//! `config.dynamic` as somebody wrote it, secrets included, and how a change keeps the secrets it does not show.

use std::fmt;

use serde_json::{Map, Value};

use super::shown::HIDDEN;

/// The section as it was given. It is never logged.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct Given(pub Map<String, Value>);

impl fmt::Debug for Given {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Given(…)")
    }
}

/// The path of a setting that says it is held back, when there is nothing to put there.
#[derive(Debug, PartialEq, Eq)]
pub struct HeldBack(pub String);

impl Given {
    /// `next` with the secrets of this one where it only says that there is one.
    ///
    /// # Errors
    ///
    /// A setting says that there is a secret, and this one has none in that place.
    pub fn complete(&self, next: &mut Map<String, Value>) -> Result<(), HeldBack> {
        next.iter_mut()
            .try_for_each(|(name, value)| complete(value, self.0.get(name), name))
    }
}

fn complete(next: &mut Value, given: Option<&Value>, path: &str) -> Result<(), HeldBack> {
    match next {
        Value::Object(settings) => settings.iter_mut().try_for_each(|(name, next)| {
            let given = given.and_then(|given| given.get(name));
            complete(next, given, &format!("{path}.{name}"))
        }),
        Value::Array(items) => items.iter_mut().enumerate().try_for_each(|(at, next)| {
            let given = given.and_then(|given| given.get(at));
            complete(next, given, &format!("{path}.{at}"))
        }),
        next if next == HIDDEN => match given {
            Some(given) => {
                *next = given.clone();
                Ok(())
            }
            None => Err(HeldBack(path.to_owned())),
        },
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests;
