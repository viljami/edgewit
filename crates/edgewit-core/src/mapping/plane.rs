//! The parameters of `xy_point` and `xy_shape` fields (ADR 0298).
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/xy-point/>
//! <https://docs.opensearch.org/3.10/field-types/supported-field-types/xy-shape/>

use serde_json::{Value, json};

use super::{FieldType, Mappings, Options, copies, given, malformed, shape::flag, values};
use crate::{error::IndexError, geo::shape::plane::point};

pub(super) const POINT: &str = "xy_point";
pub(super) const SHAPE: &str = "xy_shape";
const IGNORE_Z: &str = "ignore_z_value";

/// Those that OpenSearch takes and passes over.
const PASSED: [&str; 3] = ["boost", "similarity", "index_options"];

/// Whether `field` is one of the two.
pub(super) const fn is_on(field: &FieldType) -> bool {
    matches!(field, FieldType::XyPoint | FieldType::XyShape(_))
}

/// Whether both read `param` and do nothing with it.
pub(super) fn is_passed(field: &FieldType, param: &str) -> bool {
    is_on(field) && PASSED.contains(&param)
}

/// Reads `param` of the `xy_point` field `name` at `path` into `options`; `false` when it has none such.
///
/// # Errors
///
/// OpenSearch's for a flag that is none, and a `null_value` that is no point.
pub(super) fn set(
    options: &mut Options,
    (name, path): (&str, &str),
    param: &str,
    value: &Value,
) -> Result<bool, IndexError> {
    let kept = match param {
        malformed::PARAM | IGNORE_Z => Some(flag(name, param, value)?.into()),
        "doc_values" => (!flag(name, param, value)?).then_some(Value::Bool(false)),
        "store" => flag(name, param, value)?.then_some(Value::Bool(true)),
        // It is always indexed, in OpenSearch too.
        "index" => flag(name, param, value).map(|_| None)?,
        values::NULL if value.is_null() => None,
        values::NULL => {
            let ignore_z = skips_heights(options, path);
            let place = point::read(value, ignore_z)?;
            Some(json!({ "x": place.x, "y": place.y }))
        }
        _ => return Ok(false),
    };
    if let Some(kept) = kept {
        let options = options.entry(path.to_owned()).or_default();
        options.insert(param.to_owned(), kept);
    }
    Ok(true)
}

fn skips_heights(options: &Options, path: &str) -> bool {
    let given = options.get(path).and_then(|options| options.get(IGNORE_Z));
    given.and_then(Value::as_bool).unwrap_or(true)
}

/// Forgets what an update of the field at `path` that does not mention it takes away.
pub(super) fn reset(options: &mut Options, path: &str) {
    if let Some(options) = options.get_mut(path) {
        for param in [copies::PARAM, given::META] {
            options.remove(param);
        }
    }
}

impl Mappings {
    /// Whether the `xy_point` field at `path` passes over an altitude.
    #[must_use]
    pub fn skips_heights(&self, path: &str) -> bool {
        skips_heights(&self.options, path)
    }
}
