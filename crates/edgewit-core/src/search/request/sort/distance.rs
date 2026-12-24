//! `_geo_distance` in `sort`: how far the places of a document are from some others.
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/#sorting-by-geo-distance>

use super::{
    SortMode, SortSpec, descending, mode,
    nested::{self, Given},
};
use crate::{
    error::IndexError,
    geo::{self, Point, Refusal, distance::Distance},
    json_tree::{Field, Kind, Node},
    search::query,
};

/// What a `_geo_distance` entry has besides its field, order and mode.
#[derive(Debug, Clone, PartialEq)]
pub struct Away {
    pub from: Vec<Point>,
    pub is_plane: bool,
    /// How many metres the unit has.
    pub unit: f64,
    pub validation: Validation,
    /// An index without the field has no places, and does not fail.
    pub ignore_unmapped: bool,
}

/// What becomes of a point with a coordinate out of range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Validation {
    Strict,
    Coerce,
    IgnoreMalformed,
}

impl Away {
    /// The distances from the points to one.
    pub fn to<'a>(&'a self, point: &'a Point) -> impl Iterator<Item = f64> + 'a {
        self.from.iter().map(|&origin| {
            let distance = Distance {
                origin,
                is_plane: self.is_plane,
                unit: self.unit,
            };
            distance.to(point)
        })
    }
}

/// The entry `field` of a `sort`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for a second field or an unknown parameter, `parse_exception` for a point it cannot
/// read, and `illegal_argument_exception` for a bad value or an entry without a point.
pub(super) fn parse(field: &Field) -> Result<SortSpec, IndexError> {
    let mut away = Away {
        from: Vec::new(),
        is_plane: false,
        unit: 1.0,
        validation: Validation::Strict,
        ignore_unmapped: false,
    };
    let mut spec = SortSpec::new("", false);
    let mut named = None;
    let mut given = Given::default();
    for param in field.value.fields().unwrap_or_default() {
        let name = param.name.as_str();
        let other = || {
            named
                .filter(|named| *named != name)
                .map_or(Ok(()), |named| {
                    let reason =
                        format!("Trying to reset fieldName to [{name}], already set to [{named}].");
                    Err(IndexError::parsing(reason, param.value.pos))
                })
        };
        match &param.value.kind {
            Kind::Null => {}
            Kind::Array(items) => {
                points(items, &mut away.from)?;
                named = Some(name);
            }
            Kind::Object(_) if matches!(name, "nested" | "nested_filter") => {
                let read =
                    |value: &Node| query::parse(value).map_err(|err| Box::new((value.pos, err)));
                given.take(param, read).map_err(|refused| refused.1)?;
            }
            Kind::Object(_) => {
                other()?;
                away.from.push(point(&param.value)?);
                named = Some(name);
            }
            _ if name == "nested_path" => {
                given
                    .take(param, nested::filter)
                    .map_err(|refused| refused.1)?;
            }
            _ => {
                let text = param.value.as_text();
                if !parameter(name, &text, &mut spec, &mut away)? {
                    if !matches!(param.value.kind, Kind::String(_)) {
                        let reason = format!("[_geo_distance] does not support [{name}]");
                        return Err(IndexError::parsing(reason, param.value.pos));
                    }
                    other()?;
                    away.from.push(point(&param.value)?);
                    named = Some(name);
                }
            }
        }
    }
    let (Some(named), false) = (named, away.from.is_empty()) else {
        return Err(IndexError::illegal_argument(
            "Geo distance sorting needs at least one point.",
        ));
    };
    if spec.mode == Some(SortMode::Sum) {
        return Err(IndexError::illegal_argument(
            "sort_mode [sum] isn't supported for sorting by geo distance",
        ));
    }
    named.clone_into(&mut spec.field);
    spec.away = Some(away);
    spec.among = given.among();
    Ok(spec)
}

/// Reads the parameter `name`; false when there is none with this name.
fn parameter(
    name: &str,
    text: &str,
    spec: &mut SortSpec,
    away: &mut Away,
) -> Result<bool, IndexError> {
    let refused = |reason: String| Err(IndexError::illegal_argument(reason));
    match name {
        "order" => spec.descending = descending(text)?,
        "mode" | "sort_mode" => spec.mode = Some(mode(text)?),
        "unit" => match geo::distance::unit(text) {
            Some(metres) => away.unit = metres,
            None => return refused(format!("No distance unit match [{text}]")),
        },
        "distance_type" => match text.to_lowercase().as_str() {
            "plane" => away.is_plane = true,
            "arc" => away.is_plane = false,
            other => return refused(format!("No geo distance for [{other}]")),
        },
        "validation_method" => {
            away.validation = match text.to_uppercase().as_str() {
                "STRICT" => Validation::Strict,
                "COERCE" => Validation::Coerce,
                "IGNORE_MALFORMED" => Validation::IgnoreMalformed,
                _ => {
                    return refused(format!(
                        "operator needs to be either [COERCE, IGNORE_MALFORMED, STRICT], but not [{text}]"
                    ));
                }
            }
        }
        "ignore_unmapped" => {
            away.ignore_unmapped = match text {
                "true" => true,
                "false" => false,
                _ => {
                    return refused(format!(
                        "Failed to parse value [{text}] as only [true] or [false] are allowed."
                    ));
                }
            }
        }
        _ => return Ok(false),
    }
    Ok(true)
}

/// The points of an array: numbers in pairs, `lon` before `lat`, and any other form of a point.
fn points(items: &[Node], points: &mut Vec<Point>) -> Result<(), IndexError> {
    let mut items = items.iter();
    while let Some(item) = items.next() {
        let Some(lon) = number(item) else {
            points.push(point(item)?);
            continue;
        };
        let next = items.next();
        let lat = next.and_then(number).ok_or_else(|| {
            let token = next.map_or("END_ARRAY", Node::token);
            IndexError::parse(format!(
                "geo point parsing: expected second number but got [{token}] instead"
            ))
        })?;
        points.push(Point { lat, lon });
    }
    Ok(())
}

fn number(node: &Node) -> Option<f64> {
    match &node.kind {
        Kind::Number(number) => number.as_f64(),
        _ => None,
    }
}

fn point(node: &Node) -> Result<Point, IndexError> {
    if let Kind::Array(items) = &node.kind {
        match items.as_slice() {
            [] | [_] => {
                return Err(IndexError::parse(
                    "[geo_point] field type should have at least two dimensions",
                ));
            }
            [_, _, height, ..] => {
                return Err(IndexError::parse(format!(
                    "Exception parsing coordinates: found Z value [{:?}] but [ignore_z_value] parameter is [false]",
                    number(height).unwrap_or(f64::NAN)
                )));
            }
            _ => {}
        }
    }
    geo::parse_any(&node.to_value()).map_err(|refusal| {
        let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refusal;
        IndexError::parse(why)
    })
}

#[cfg(test)]
mod tests;
