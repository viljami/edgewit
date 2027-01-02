//! `lower_bounds` and `upper_bounds` of `min_max`: the least and the most a query's scores may be, one of each query.

use serde_json::{Map, Value};

use super::LEAST;
use crate::{error::IndexError, ingest::java};

/// How many bounds there may be: as many as a `hybrid` may have queries.
const MOST: usize = 5;

/// How large a bound may be, either way.
const LIMIT: f32 = 10_000.0;

/// The bounds of every query.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Bounds {
    pub lower: Option<Vec<Bound>>,
    pub upper: Option<Vec<Bound>>,
    /// The bounds as an explanation names them.
    pub(super) shown: String,
}

/// One bound.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bound {
    mode: Mode,
    at: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// Scores within the bound are measured from it.
    Apply,
    /// The same, and those beyond it count as if they were at it.
    Clip,
    /// The bound does not count.
    Ignore,
}

/// The bounds of one query.
#[derive(Debug, Clone, Copy)]
pub(super) struct Both {
    lower: Option<Bound>,
    upper: Option<Bound>,
}

impl Bounds {
    /// Reads the `parameters` of `min_max`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception`.
    pub fn parse(parameters: &Map<String, Value>) -> Result<Self, IndexError> {
        const LOWER: &str = "lower_bounds";
        const UPPER: &str = "upper_bounds";
        let known = parameters.iter().all(|(name, value)| match name.as_str() {
            LOWER => has_only(value, "min_score"),
            UPPER => has_only(value, "max_score"),
            _ => false,
        });
        if !known {
            return Err(unrecognized());
        }
        Ok(Self {
            lower: list(parameters, LOWER, ("min_score", 0.0))?,
            upper: list(parameters, UPPER, ("max_score", 1.0))?,
            shown: [
                shown(parameters.get(LOWER), "lower", ("min_score", "0.0")),
                shown(parameters.get(UPPER), "upper", ("max_score", "1.0")),
            ]
            .concat(),
        })
    }

    /// Checks that there is a bound for each of `queries`, if there are any.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` when there are more or fewer.
    pub fn check(&self, queries: usize) -> Result<(), IndexError> {
        let fits = |bounds: &Option<Vec<Bound>>| {
            bounds.as_ref().is_none_or(|bounds| bounds.len() == queries)
        };
        if fits(&self.lower) && fits(&self.upper) {
            return Ok(());
        }
        Err(IndexError::illegal_argument(format!(
            "expected bounds array to contain {queries} elements matching the number of sub-queries, but found a \
             mismatch"
        )))
    }

    pub(super) fn of(&self, query: usize) -> Both {
        let bound = |bounds: &Option<Vec<Bound>>| bounds.as_ref()?.get(query).copied();
        Both {
            lower: bound(&self.lower),
            upper: bound(&self.upper),
        }
    }
}

impl Both {
    /// Where `score` is between the `least` and the `most` of its query, from 0.001 to 1.
    pub(super) fn normalized(self, score: f32, least: f32, most: f32) -> f32 {
        let same = |a: f32, b: f32| a.total_cmp(&b).is_eq();
        if same(least, most) && same(most, score) {
            return 1.0;
        }
        let bottom = match self.lower {
            Some(Bound {
                mode: Mode::Apply,
                at,
            }) if most > at && score > at => at,
            Some(Bound {
                mode: Mode::Clip,
                at,
            }) if most >= at => {
                if score < at {
                    return LEAST;
                }
                at
            }
            _ => least,
        };
        let top = match self.upper {
            Some(Bound {
                mode: Mode::Apply,
                at,
            }) if least < at && score < at => at,
            Some(Bound {
                mode: Mode::Clip,
                at,
            }) if least <= at => {
                if score > at {
                    return 1.0;
                }
                at
            }
            _ => most,
        };
        if same(top, bottom) {
            return 1.0;
        }
        let place = (score - bottom) / (top - bottom);
        if place == 0.0 { LEAST } else { place }
    }
}

/// OpenSearch's error for a parameter that no normalization has.
#[must_use]
pub fn unrecognized() -> IndexError {
    IndexError::illegal_argument("unrecognized parameters in normalization technique")
}

/// Whether the bounds `value` have a `mode` and `score` alone. Of a value that is no list, [`list`] says more.
fn has_only(value: &Value, score: &str) -> bool {
    let known =
        |bound: &Map<String, Value>| bound.keys().all(|name| name == "mode" || name == score);
    match value {
        Value::Object(bound) => known(bound),
        Value::Array(bounds) => bounds
            .iter()
            .all(|bound| bound.as_object().is_some_and(known)),
        _ => false,
    }
}

/// The bounds `given` on the `side` of the scores, as OpenSearch's explanations name them: the scores as they were
/// written.
fn shown(given: Option<&Value>, side: &str, (score, default): (&str, &str)) -> String {
    let Some(Value::Array(bounds)) = given else {
        return String::new();
    };
    let bounds: Vec<String> = bounds
        .iter()
        .map(|bound| {
            let mode = text(bound, "mode").to_lowercase();
            let mode = if mode.trim().is_empty() {
                "apply"
            } else {
                &mode
            };
            let at = match text(bound, score) {
                at if at.is_empty() => default.to_owned(),
                at => at,
            };
            format!("({mode}, {at})")
        })
        .collect();
    format!(", {side} bounds [{}]", bounds.join(", "))
}

/// The parameter `name` of `bound` as text, which is empty without it.
fn text(bound: &Value, name: &str) -> String {
    let value = bound.get(name).filter(|value| !value.is_null());
    value.map(java::to_string).unwrap_or_default()
}

fn list(
    parameters: &Map<String, Value>,
    name: &str,
    score: (&str, f32),
) -> Result<Option<Vec<Bound>>, IndexError> {
    let Some(given) = parameters.get(name) else {
        return Ok(None);
    };
    let Value::Array(bounds) = given else {
        return Err(IndexError::illegal_argument(format!(
            "{name} must be a List"
        )));
    };
    if bounds.len() > MOST {
        return Err(IndexError::illegal_argument(format!(
            "{name} size {} should be less than or equal to {MOST}",
            bounds.len()
        )));
    }
    let bounds = bounds.iter().map(|bound| Bound::parse(bound, score));
    bounds.collect::<Result<_, _>>().map(Some)
}

impl Bound {
    fn parse(bound: &Value, (score, default): (&str, f32)) -> Result<Self, IndexError> {
        let mode = text(bound, "mode");
        let mode = match mode.to_uppercase().as_str() {
            "APPLY" => Mode::Apply,
            "CLIP" => Mode::Clip,
            "IGNORE" => Mode::Ignore,
            other if other.trim().is_empty() => Mode::Apply,
            _ => {
                return Err(IndexError::illegal_argument(format!(
                    "invalid mode: {mode}, valid values are: apply, clip, ignore"
                )));
            }
        };
        let given = bound.get(score).filter(|value| !value.is_null());
        if given.is_none() {
            return Ok(Self { mode, at: default });
        }
        let at = text(bound, score);
        let at: f32 = at.trim().parse().map_err(|_| {
            let why = format!("invalid format for {score}: must be a valid float value");
            IndexError::illegal_argument(why).with_caused_by(IndexError::number_format(&at))
        })?;
        if !(-LIMIT..=LIMIT).contains(&at) {
            return Err(IndexError::illegal_argument(format!(
                "{score} must be a valid finite number between -10000.000000 and 10000.000000"
            )));
        }
        Ok(Self { mode, at })
    }
}

#[cfg(test)]
mod tests;
