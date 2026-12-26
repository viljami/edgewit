//! `geohash_grid`, `geotile_grid` and `geohex_grid`: buckets of places by the cell of a grid they are in.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geohash-grid/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geotile-grid/>
//! <https://docs.opensearch.org/3.10/aggregations/bucket/geohex-grid/>

use serde_json::Value;

use super::{
    body::{mistyped, refused, unknown},
    request::AggKind,
};
use crate::{
    error::IndexError,
    geo::{
        self, Refusal,
        bounds::{Bounds, CORNERS, Sides},
        cell::Grid,
        hash,
    },
    json_tree::{Field, Kind},
};

/// The most buckets, unless the request says otherwise.
const SIZE: usize = 10_000;

#[derive(Debug, Clone, PartialEq)]
pub struct Cells {
    pub grid: Grid,
    pub precision: u8,
    pub size: usize,
    /// `bounds`: only the places in this box.
    pub bounds: Option<Bounds>,
    /// Whether every cell shows, from the least: the source of a `composite`.
    pub is_source: bool,
}

impl Cells {
    /// The name of the aggregation.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self.grid {
            Grid::Geohash => "geohash_grid",
            Grid::Tile => "geotile_grid",
            Grid::Hexagon => "geohex_grid",
        }
    }

    /// Whether it counts shapes too.
    #[must_use]
    pub fn takes_shapes(&self) -> bool {
        self.grid != Grid::Hexagon && !self.is_source
    }
}

/// The parameters in `fields` of the aggregation `called` so, a grid.
///
/// # Errors
///
/// OpenSearch's `x_content_parse_exception` for an unknown or invalid one.
pub(super) fn parse(grid: Grid, called: &str, fields: &[&Field]) -> Result<AggKind, IndexError> {
    let mut cells = Cells {
        grid,
        precision: match grid {
            Grid::Geohash | Grid::Hexagon => 5,
            Grid::Tile => 7,
        },
        size: SIZE,
        bounds: None,
        is_source: false,
    };
    let name = cells.name();
    for field in fields {
        let refused = |cause| refused(name, field, field.value.pos, cause);
        let count = |shown: &str| {
            let count = whole(field).ok_or_else(|| mistyped(name, field))?;
            count.map_err(refused).and_then(|count| {
                usize::try_from(count)
                    .ok()
                    .filter(|count| *count > 0)
                    .ok_or_else(|| {
                        refused(IndexError::illegal_argument(format!(
                            "[{shown}] must be greater than 0. Found [{count}] in [{called}]"
                        )))
                    })
            })
        };
        match field.name.as_str() {
            "precision" => {
                let read = match whole(field).ok_or_else(|| mistyped(name, field))? {
                    Err(_) if grid == Grid::Geohash => letters(&field.value.as_text()),
                    read => read.and_then(|precision| within(grid, precision)),
                };
                cells.precision = read.map_err(refused)?;
            }
            "size" => cells.size = count("size")?,
            "shard_size" => {
                count("shardSize")?;
            }
            "bounds" => cells.bounds = bounds(name, field)?,
            _ => return Err(unknown(name, field)),
        }
    }
    Ok(AggKind::Grid(cells))
}

/// The whole number `field` gives, a fraction cut off, or why its text is none; `None` for a value of another type.
pub(super) fn whole(field: &Field) -> Option<Result<i64, IndexError>> {
    match &field.value.kind {
        Kind::Number(number) => Some(Ok(number
            .as_i64()
            .unwrap_or_else(|| super::values::to_i64(number.as_f64().unwrap_or_default())))),
        Kind::String(text) => Some(text.parse().map_err(|_| IndexError::number_format(text))),
        _ => None,
    }
}

fn within(grid: Grid, precision: i64) -> Result<u8, IndexError> {
    let (known, name, end) = match grid {
        Grid::Geohash => (1..=12, "geohash aggregation precision", ""),
        Grid::Tile => (0..=29, "geotile_grid precision", ""),
        Grid::Hexagon => (0..=15, "precision", " "),
    };
    u8::try_from(precision)
        .ok()
        .filter(|precision| known.contains(precision))
        .ok_or_else(|| {
            let (least, most) = known.into_inner();
            IndexError::illegal_argument(format!(
                "Invalid {name} of {precision}{end}. Must be between {least} and {most}."
            ))
        })
}

/// How many letters a geohash needs for a cell of the size `distance`, such as `10km`.
fn letters(distance: &str) -> Result<u8, IndexError> {
    let metres = geo::distance::metres(distance)?;
    let letters = i64::try_from(hash::length_for(metres)).unwrap_or(i64::MAX);
    within(Grid::Geohash, letters).map_err(|cause| {
        IndexError::illegal_argument(format!("precision too high [{distance}]"))
            .with_caused_by(cause)
    })
}

/// The box that `field` gives; none when a side is missing.
fn bounds(name: &str, field: &Field) -> Result<Option<Bounds>, IndexError> {
    let Some(corners) = field.value.fields() else {
        return Err(mistyped(name, field));
    };
    let mut sides = Sides::default();
    for corner in corners {
        let refused = |why: String| {
            let cause = IndexError::parse(why);
            refused(name, field, corner.value.pos, cause)
        };
        let value = corner.value.to_value();
        if let Some(side) = sides.side(&corner.name) {
            let degrees = match &value {
                Value::String(text) => text.parse().ok(),
                value => value.as_f64(),
            };
            let why = || refused(format!("numeric value expected in [{}]", corner.name));
            *side = Some(degrees.ok_or_else(why)?);
        } else if CORNERS.contains(&corner.name.as_str()) {
            let point = geo::parse_any(&value).map_err(|refusal| {
                let (Refusal::Malformed(why) | Refusal::OutOfRange(why)) = refusal;
                refused(why)
            })?;
            sides.corner(&corner.name, &value, point);
        } else if corner.name == "wkt" {
            let envelope = value.as_str().and_then(envelope);
            sides = envelope.ok_or_else(|| refused("failed to parse WKT bounding box".into()))?;
        } else {
            return Err(refused(format!(
                "failed to parse bounding box. unexpected field [{}]",
                corner.name
            )));
        }
    }
    Ok(sides.bounds())
}

/// The sides of `BBOX (west, east, north, south)`.
fn envelope(text: &str) -> Option<Sides> {
    let (word, sides) = text.trim().split_once('(')?;
    let is_box = ["BBOX", "ENVELOPE"].contains(&word.trim().to_uppercase().as_str());
    let sides = sides.strip_suffix(')').filter(|_| is_box)?;
    let sides: Vec<f64> = sides
        .split(',')
        .map(|side| side.trim().parse().ok())
        .collect::<Option<_>>()?;
    let [left, right, top, bottom] = sides[..] else {
        return None;
    };
    Some(Sides {
        top: Some(top),
        left: Some(left),
        bottom: Some(bottom),
        right: Some(right),
    })
}

#[cfg(test)]
mod tests;
