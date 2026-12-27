//! The `hll` field type (ADR 0394): the `HyperLogLog++` sketch of many values as Base64 text ([`crate::sketch`]), which only
//! a `cardinality` aggregation reads.
//!
//! It has a column and nothing to search, which is kept as the `index` that other fields have.

use serde_json::{Map, Value};

use super::{
    FieldType, copies, given,
    options::{self, Options},
};
use crate::{error::IndexError, sketch::PRECISIONS};

pub(super) const HLL: &str = "hll";
const PRECISION: &str = "precision";

/// Reads `param` into the `precision` and the `options`; `false` for one that the type does not have.
///
/// # Errors
///
/// OpenSearch's for a value that it refuses.
pub(super) fn set(
    options: &mut Options,
    path: &str,
    (name, precision): (&str, &mut u32),
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    match param {
        PRECISION | "index" | "doc_values" | "store" if value.is_null() => {
            Err(given::null(param, name, HLL))
        }
        PRECISION => {
            let given = given::int(value)?;
            let known = u32::try_from(given).ok();
            *precision = known
                .filter(|given| PRECISIONS.contains(given))
                .ok_or_else(|| {
                    IndexError::illegal_argument(format!(
                        "precision must be between {} and {}, got: {given}",
                        PRECISIONS.start(),
                        PRECISIONS.end()
                    ))
                })?;
            Ok(true)
        }
        "index" | "doc_values" | "store" => options::leaf_param(options, path, param, value),
        copies::PARAM | given::META => {
            let field = FieldType::Hll(*precision);
            given::set(options, path, (name, &field), param, value)
        }
        // Read and forgotten by OpenSearch.
        "boost" | "index_options" | "similarity" => Ok(true),
        _ => Ok(false),
    }
}

/// Checks what the mapping of the field at `path` asks for, and notes that it has nothing to search.
///
/// # Errors
///
/// OpenSearch's for one that is to be searched or stored, or is to have no column.
pub(super) fn settle(options: &mut Options, path: &str) -> Result<(), IndexError> {
    let given = options.entry(path.to_owned()).or_default();
    for (param, wanted, verb) in [
        ("index", false, "set"),
        ("store", false, "set"),
        ("doc_values", true, "disable"),
    ] {
        if given.remove(param).is_some_and(|asked| asked != wanted) {
            let why = format!("Cannot {verb} [{param}] on field of type [{HLL}]");
            return Err(IndexError::mapper_parsing(why));
        }
    }
    given.insert("index".to_owned(), false.into());
    Ok(())
}

/// The definition that `GET` shows.
pub(super) fn render(precision: u32) -> Value {
    let mut shown = Map::from_iter([("type".to_owned(), HLL.into())]);
    if precision != crate::sketch::DEFAULT_PRECISION {
        shown.insert(PRECISION.to_owned(), precision.into());
    }
    shown.into()
}

#[cfg(test)]
mod tests;
