//! `geo_distance`: buckets of places by how far they are from one.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geo-distance/>

use serde_json::{Map, Value, json};

use super::{
    body::{flag, invalid_at, mistyped, objects, refused, text, unknown},
    render::{java_double, number},
    request::AggKind,
};
use crate::{
    error::{ErrorKind, IndexError},
    geo::{self, Point, Refusal, distance::Distance},
    json_tree::{Field, Kind, Node, Pos},
};

const NAME: &str = "geo_distance";

#[derive(Debug, Clone, PartialEq)]
pub struct Rings {
    pub distance: Distance,
    pub rings: Vec<Ring>,
    pub keyed: bool,
}

/// The places as far away as `from`, and nearer than `to`.
#[derive(Debug, Clone, PartialEq)]
pub struct Ring {
    key: Option<String>,
    pub from: f64,
    pub to: f64,
}

/// The parameters in `fields` of the aggregation `called` so.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one, and `illegal_argument_exception` without an
/// origin.
pub(super) fn parse(called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let (mut origin, mut rings, mut keyed) = (None, Vec::new(), false);
    let (mut unit, mut is_plane) = (1.0, false);
    for field in fields {
        let known = |found: Option<_>, why: String| {
            let cause = IndexError::illegal_argument(why);
            found.ok_or_else(|| refused(NAME, field, field.value.pos, cause))
        };
        match field.name.as_str() {
            "origin" | "center" | "point" | "por" => origin = Some(place(field)?),
            "ranges" => {
                for item in objects(NAME, field)? {
                    rings.push(ring(field, item)?);
                }
            }
            "unit" => {
                let name = text(NAME, field)?;
                let why = format!("No distance unit match [{name}]");
                unit = known(geo::distance::unit(&name), why)?;
            }
            "distance_type" => {
                let name = text(NAME, field)?.to_lowercase();
                is_plane = name == "plane";
                let is_known = is_plane || name == "arc";
                known(
                    is_known.then_some(0.0),
                    format!("No geo distance for [{name}]"),
                )?;
            }
            "keyed" => keyed = flag(NAME, field)?,
            _ => return Err(unknown(NAME, field)),
        }
    }
    let Some(origin) = origin else {
        return Err(IndexError::illegal_argument(format!(
            "Aggregation [{called}] must define an [origin]."
        )));
    };
    Ok(AggKind::GeoDistance(Box::new(Rings {
        distance: Distance {
            origin,
            is_plane,
            unit,
        },
        rings,
        keyed,
    })))
}

/// The place that `field` gives.
fn place(field: &Field) -> Result<Point, IndexError> {
    let node = &field.value;
    let malformed = |pos: Pos, why: &str| invalid_at(NAME, field, pos, why.to_owned());
    match &node.kind {
        Kind::String(text) => geo::parse_any(&text.as_str().into()).map_err(|refusal| {
            let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refusal;
            let cause = IndexError::parse(why.clone());
            let cause = cause.with_caused_by(IndexError::illegal_argument(why));
            refused(NAME, field, node.pos, cause)
        }),
        Kind::Array(items) => {
            let number = |place: usize| items.get(place).and_then(degrees);
            match (number(0), number(1), items.get(2)) {
                (Some(lon), Some(lat), None) => Ok(Point { lat, lon }),
                (_, _, extra) => Err(malformed(
                    extra.map_or(node.end, |extra| extra.pos),
                    "malformed [origin]: a geo point array must be of the form [lon, lat]",
                )),
            }
        }
        Kind::Object(parts) => {
            let find = |name| parts.iter().find(|part| part.name == name);
            let number = |name| find(name).and_then(|part| degrees(&part.value));
            if let (Some(lat), Some(lon)) = (number("lat"), number("lon")) {
                return Ok(Point { lat, lon });
            }
            let last = parts.last().map_or("null", |part| &part.name);
            let why = format!(
                "malformed [{last}] geo point object. either [lat] or [lon] (or both) are missing"
            );
            Err(malformed(node.end, &why))
        }
        _ => Err(mistyped(NAME, field)),
    }
}

fn degrees(node: &Node) -> Option<f64> {
    match &node.kind {
        Kind::Number(number) => number.as_f64(),
        _ => None,
    }
}

fn ring(field: &Field, item: &Node) -> Result<Ring, IndexError> {
    let token = |token: &str, pos| {
        let why = format!("Failed to parse object: unexpected token [{token}] found");
        invalid_at(NAME, field, pos, why)
    };
    let Some(parts) = item.fields() else {
        return Err(token("END_ARRAY", field.value.end));
    };
    let (mut key, mut bounds, mut texts) = (None, (0.0, f64::INFINITY), (None, None));
    for part in parts {
        let pos = part.value.pos;
        match (part.name.as_str(), &part.value.kind) {
            ("from", Kind::Number(from)) => bounds.0 = from.as_f64().unwrap_or(0.0),
            ("to", Kind::Number(to)) => bounds.1 = to.as_f64().unwrap_or(f64::INFINITY),
            ("from", Kind::String(from)) => texts.0 = Some(from),
            ("to", Kind::String(to)) => texts.1 = Some(to),
            ("key", Kind::String(name)) => key = Some(name.clone()),
            ("from" | "to" | "key", Kind::Null) => {}
            (_, Kind::Bool(_) | Kind::Array(_) | Kind::Object(_)) => {
                return Err(token(part.value.token(), pos));
            }
            (name, _) => {
                let why = format!("Failed to parse object: unknown field [{name}] found");
                return Err(invalid_at(NAME, field, pos, why));
            }
        }
    }
    if texts != (None, None) {
        // OpenSearch reads both as texts once one is.
        let bound = |text: Option<&String>| {
            let text = text.ok_or_else(|| {
                IndexError::of(
                    ErrorKind::NullPointerException,
                    "Cannot invoke \"String.length()\" because \"in\" is null",
                )
            })?;
            text.parse().map_err(|_| IndexError::number_format(text))
        };
        let both = bound(texts.0).and_then(|from| Ok((from, bound(texts.1)?)));
        bounds = both.map_err(|cause| refused(NAME, field, item.end, cause))?;
    }
    Ok(Ring {
        key,
        from: bounds.0,
        to: bounds.1,
    })
}

impl Rings {
    /// The key of each ring, and its bounds as they show.
    pub fn shown(&self) -> impl Iterator<Item = (String, Map<String, Value>)> {
        self.rings.iter().map(|ring| {
            let key = ring.key.clone().unwrap_or_else(|| {
                let bound = |x: f64| {
                    if x == 0.0 || x.is_infinite() {
                        "*".to_owned()
                    } else {
                        java_double(x)
                    }
                };
                format!("{}-{}", bound(ring.from), bound(ring.to))
            });
            let mut bounds = Map::new();
            bounds.insert("from".into(), number(ring.from));
            if ring.to.is_finite() {
                bounds.insert("to".into(), number(ring.to));
            }
            (key, bounds)
        })
    }

    /// The query, as query DSL of Edgewit's own ([`crate::search::geo_query::bucket`]), for the documents of `bucket`
    /// that have a place in `field`.
    #[must_use]
    pub fn condition(&self, field: &str, bucket: &Value) -> Value {
        let Distance {
            origin,
            is_plane,
            unit,
        } = self.distance;
        json!({"_geo_bucket": {"field": field, "ring": {
            "origin": [origin.lon, origin.lat], "is_plane": is_plane, "unit": unit,
            "from": bucket["from"], "to": bucket["to"],
        }}})
    }
}

#[cfg(test)]
mod tests;
