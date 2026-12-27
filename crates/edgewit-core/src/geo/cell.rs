//! The cells of the grids that aggregations put places in: geohashes, the tiles of web maps and the hexagons of H3. A cell
//! is a number, the one OpenSearch orders its buckets by.

use std::str::FromStr;

use h3o::{CellIndex, LatLng, Resolution};
use num_traits::AsPrimitive;

use super::{Point, hash};

/// How far the zoom of a tile is up in its number, and its column.
pub(super) const COLUMN: u32 = 29;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grid {
    Geohash,
    /// `zoom/x/y`, on the Mercator projection.
    Tile,
    /// A hexagon, or one of the twelve pentagons between them.
    Hexagon,
}

impl Grid {
    /// The cell that `point` is in: a geohash of `precision` letters, a tile at the zoom `precision`, or a
    /// hexagon of that resolution.
    #[must_use]
    pub fn cell(self, point: &Point, precision: u8) -> i64 {
        match self {
            Self::Geohash => hash::number(*point, precision),
            Self::Tile => {
                let tiles = f64::from(1_u32 << precision);
                let most = (1_i64 << precision) - 1;
                let clamped = |place: f64| -> i64 {
                    let place: i64 = place.floor().as_();
                    place.clamp(0, most)
                };
                let sine = (std::f64::consts::FRAC_PI_2 - point.lat.to_radians()).cos();
                let down = 0.5 - ((1.0 + sine) / (1.0 - sine)).ln() / (4.0 * std::f64::consts::PI);
                let x = clamped((point.lon + 180.0) / 360.0 * tiles);
                i64::from(precision) << (2 * COLUMN) | x << COLUMN | clamped(down * tiles)
            }
            Self::Hexagon => {
                hexagon(point, precision).map_or(0, |cell| u64::from(cell).cast_signed())
            }
        }
    }

    /// The name of `cell`.
    #[must_use]
    pub fn name(self, cell: i64) -> String {
        match self {
            Self::Geohash => hash::name(cell),
            Self::Tile => {
                let part = |bits: u32| cell >> bits & ((1 << COLUMN) - 1);
                format!("{}/{}/{}", cell >> (2 * COLUMN), part(COLUMN), part(0))
            }
            Self::Hexagon => format!("{cell:x}"),
        }
    }

    /// The number of the tile `zoom/x/y`, whether or not there is one.
    #[must_use]
    pub fn tile(name: &str) -> Option<i64> {
        let mut parts = name
            .split('/')
            .map(|part| part.parse::<i32>().map(i64::from));
        let mut part = || parts.next()?.ok();
        let (zoom, x, y) = (part()?, part()?, part()?);
        parts
            .next()
            .is_none()
            .then_some(zoom << (2 * COLUMN) | x << COLUMN | y)
    }

    /// The precision and the number of the cell called `name`.
    #[must_use]
    pub fn named(self, name: &str) -> Option<(u8, i64)> {
        match self {
            Self::Geohash => {
                let precision = u8::try_from(name.len()).ok()?;
                let corner = hash::corner(name).ok()?;
                Some((precision, hash::number(corner, precision)))
            }
            Self::Tile => {
                let mut parts = name.split('/').map(str::parse::<i64>);
                let (zoom, x, y) = (
                    parts.next()?.ok()?,
                    parts.next()?.ok()?,
                    parts.next()?.ok()?,
                );
                let precision = u8::try_from(zoom).ok().filter(|zoom| *zoom <= 29)?;
                Some((precision, zoom << (2 * COLUMN) | x << COLUMN | y))
            }
            Self::Hexagon => {
                let cell = CellIndex::from_str(name).ok()?;
                Some((cell.resolution().into(), u64::from(cell).cast_signed()))
            }
        }
    }
}

/// The hexagon around a point; none for a resolution that there is not.
fn hexagon(point: &Point, resolution: u8) -> Option<CellIndex> {
    let place = LatLng::new(point.lat, point.lon).ok()?;
    Some(place.to_cell(Resolution::try_from(resolution).ok()?))
}

#[cfg(test)]
mod tests;
