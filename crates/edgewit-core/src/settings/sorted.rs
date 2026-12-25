//! `index.sort`: the order in which an index keeps its documents (ADR 0273).
//! <https://docs.opensearch.org/3.10/im-plugin/index-settings/>

use std::fmt::Display;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use super::default_fields::items;
use crate::{
    error::IndexError,
    kept_order::Entry,
    search::request::{Missing, SortMode},
};

pub(super) const PREFIX: &str = "index.sort.";

/// Refuses an item of a setting.
type Check = fn(&str) -> Result<(), IndexError>;

/// The settings as they were given, a list as its JSON.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Sorted {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    field: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    order: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    mode: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    missing: Option<String>,
}

impl Sorted {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        *self == Self::default()
    }

    /// Sets the setting `name`, which comes after [`PREFIX`]; `false` for one that is not known.
    pub(super) fn set(&mut self, name: &str, value: Option<&str>) -> Result<bool, IndexError> {
        let (place, check): (_, Check) = match name {
            "field" => (&mut self.field, |_| Ok(())),
            "order" => (&mut self.order, |item| descending(item).map(drop)),
            "mode" => (&mut self.mode, |item| mode(item).map(drop)),
            "missing" => (&mut self.missing, |item| missing(item).map(drop)),
            _ => return Ok(false),
        };
        value.map_or(Ok(()), |value| {
            items(value).iter().try_for_each(|item| check(item))
        })?;
        *place = value.map(str::to_owned);
        Ok(true)
    }

    /// The settings under `sort`, as `GET` shows them.
    #[must_use]
    pub fn render(&self) -> Value {
        let settings = [
            ("field", &self.field),
            ("order", &self.order),
            ("mode", &self.mode),
            ("missing", &self.missing),
        ];
        let shown = settings.into_iter().filter_map(|(name, value)| {
            let value = super::default_fields::as_given(value.as_deref()?);
            Some((name.to_owned(), value))
        });
        Value::Object(shown.collect::<Map<_, _>>())
    }

    /// What the documents are ordered by.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when there are not as many orders, modes or missing values as fields.
    pub fn entries(&self) -> Result<Vec<Entry>, IndexError> {
        let fields = self.field.as_deref().map(items).unwrap_or_default();
        let orders = each(
            &fields,
            "order",
            self.order.as_deref(),
            descending,
            |down| {
                if *down { "desc" } else { "asc" }
            },
        )?;
        let modes = each(&fields, "mode", self.mode.as_deref(), mode, |mode| {
            if *mode == SortMode::Max { "MAX" } else { "MIN" }
        })?;
        let missing = each(
            &fields,
            "missing",
            self.missing.as_deref(),
            missing,
            |place| {
                if *place == Missing::First {
                    "_first"
                } else {
                    "_last"
                }
            },
        )?;
        let entries = fields.into_iter().enumerate().map(|(place, field)| Entry {
            field,
            descending: orders.get(place).copied().unwrap_or_default(),
            mode: modes.get(place).copied(),
            missing: missing.get(place).cloned().unwrap_or(Missing::Last),
        });
        Ok(entries.collect())
    }
}

/// The items of the setting `name`, one for each of `fields`, or none when it is not given.
fn each<T, S: Display>(
    fields: &[String],
    name: &str,
    given: Option<&str>,
    read: impl Fn(&str) -> Result<T, IndexError>,
    show: impl Fn(&T) -> S,
) -> Result<Vec<T>, IndexError> {
    let Some(given) = given else {
        return Ok(Vec::new());
    };
    let values = items(given);
    let values: Vec<T> = values
        .iter()
        .map(|item| read(item))
        .collect::<Result<_, _>>()?;
    if values.len() == fields.len() {
        return Ok(values);
    }
    let shown: Vec<String> = values.iter().map(|value| show(value).to_string()).collect();
    Err(IndexError::illegal_argument(format!(
        "index.sort.field:[{}] index.sort.{name}:[{}], size mismatch",
        fields.join(", "),
        shown.join(", ")
    )))
}

fn descending(order: &str) -> Result<bool, IndexError> {
    match order.to_lowercase().as_str() {
        "asc" => Ok(false),
        "desc" => Ok(true),
        _ => Err(IndexError::illegal_argument(format!(
            "Illegal sort order:{order}"
        ))),
    }
}

fn mode(mode: &str) -> Result<SortMode, IndexError> {
    let reason = match mode.to_lowercase().as_str() {
        "min" => return Ok(SortMode::Min),
        "max" => return Ok(SortMode::Max),
        "sum" | "avg" | "median" => {
            let name = mode.to_uppercase();
            format!("Illegal index sort mode:[{name}], must be one of [MAX, MIN]")
        }
        _ => format!("Illegal sort mode: {mode}"),
    };
    Err(IndexError::illegal_argument(reason))
}

fn missing(place: &str) -> Result<Missing, IndexError> {
    match place {
        "_last" => Ok(Missing::Last),
        "_first" => Ok(Missing::First),
        _ => Err(IndexError::illegal_argument(format!(
            "Illegal missing value:[{place}], must be one of [_last, _first]"
        ))),
    }
}

#[cfg(test)]
mod tests;
