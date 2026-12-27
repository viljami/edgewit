//! The parameters of a `geo_shape` field (ADR 0199), and of an `xy_shape` one (ADR 0298).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/geo-shape/>

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::{given, malformed, options::Options};
use crate::{
    analysis::params,
    error::IndexError,
    geo::shape::{Reading, Surface},
};

pub(super) const SHAPE: &str = "geo_shape";

/// The parameters that OpenSearch's older `geo_shape` had, which indexed cells of a grid.
const GRID: [&str; 6] = [
    "strategy",
    "tree",
    "precision",
    "tree_levels",
    "distance_error_pct",
    "points_only",
];

/// How a field reads its shapes, as far as the mapping says.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ShapeField {
    /// Whether the outer edge of an area goes counterclockwise: `orientation`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    right: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    coerce: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ignore_z: Option<bool>,
}

impl ShapeField {
    /// Reads `param` of the field `name` at `path`.
    ///
    /// # Errors
    ///
    /// OpenSearch's for a bad value, and for a parameter that it does not have; Edgewit's for one of [`GRID`], which a field
    /// on a flat map passes over, as OpenSearch does.
    pub(super) fn set(
        &mut self,
        options: &mut Options,
        (name, path): (&str, &str),
        param: &str,
        value: &Value,
        on: Surface,
    ) -> Result<(), IndexError> {
        let mut keep = |unless: Option<bool>| -> Result<(), IndexError> {
            let flag = flag(name, param, value)?;
            if unless != Some(flag) {
                let options = options.entry(path.to_owned()).or_default();
                options.insert(param.to_owned(), flag.into());
            }
            Ok(())
        };
        match param {
            "orientation" => self.right = Some(orientation(value)?),
            "coerce" => self.coerce = Some(flag(name, param, value)?),
            "ignore_z_value" => self.ignore_z = Some(flag(name, param, value)?),
            malformed::PARAM => keep(None)?,
            "doc_values" => keep(Some(on == Surface::Globe))?,
            "store" => keep(Some(false))?,
            // It is always indexed, in OpenSearch too.
            "index" => {
                flag(name, param, value)?;
            }
            _ if GRID.contains(&param) && on == Surface::Plane => {}
            _ if GRID.contains(&param) => {
                return Err(IndexError::mapper_parsing(format!(
                    "parameter [{param}] of type [{SHAPE}] on field [{name}] is not supported by Edgewit"
                )));
            }
            _ => {
                return Err(super::options::unsupported(
                    name,
                    &Map::from_iter([(param.to_owned(), value.clone())]),
                    &[],
                ));
            }
        }
        Ok(())
    }

    /// Takes over what `added` says.
    pub(super) fn merge(&mut self, added: &Self) {
        self.right = added.right.or(self.right);
        self.coerce = added.coerce.or(self.coerce);
        self.ignore_z = added.ignore_z.or(self.ignore_z);
    }

    pub(super) fn render(&self, kind: &str) -> Value {
        let mut out = json!({ "type": kind });
        if let Some(right) = self.right {
            out["orientation"] = if right { "RIGHT" } else { "LEFT" }.into();
        }
        let flags = [("coerce", self.coerce), ("ignore_z_value", self.ignore_z)];
        for (name, flag) in flags {
            if let Some(flag) = flag {
                out[name] = flag.into();
            }
        }
        out
    }

    #[must_use]
    pub fn reading(&self, on: Surface) -> Reading {
        Reading {
            on,
            right: self.right.unwrap_or(true),
            coerce: self.coerce.unwrap_or(false),
            ignore_z: self.ignore_z.unwrap_or(true),
        }
    }
}

pub(super) fn flag(name: &str, param: &str, value: &Value) -> Result<bool, IndexError> {
    given::named_flag(&format!("{name}.{param}"), value)
}

fn orientation(value: &Value) -> Result<bool, IndexError> {
    let given = params::text(value);
    match given.to_lowercase().as_str() {
        "right" | "counterclockwise" | "ccw" => Ok(true),
        "left" | "clockwise" | "cw" => Ok(false),
        _ => Err(IndexError::illegal_argument(format!(
            "Unknown orientation [{given}]"
        ))),
    }
}

/// Refuses an update that changes the `doc_values` or the `store` of the field at `path`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception`.
pub(super) fn unchanged(from: &Options, to: &Options, path: &str) -> Result<(), IndexError> {
    let given = |options: &Options, param: &str| options.get(path)?.get(param).cloned();
    let changed: Vec<String> = ["doc_values", "store"]
        .into_iter()
        .filter(|param| given(from, param) != given(to, param))
        .map(|param| format!("mapper [{path}] has different [{param}] values"))
        .collect();
    if changed.is_empty() {
        return Ok(());
    }
    Err(IndexError::illegal_argument(format!(
        "Mapper for [{path}] conflicts with existing mapping:\n[{}]",
        changed.join(", ")
    )))
}

#[cfg(test)]
mod tests;
