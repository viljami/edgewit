//! The edges of an area and its holes, laid out so that an area across the antimeridian is in one piece, with longitudes
//! past 180. OpenSearch cuts it in two there (`GeoPolygonDecomposer`), and its rules are these: an outer edge that goes
//! the wrong way round and is wider than 180 degrees goes around the other side of the Earth.

use std::collections::HashSet;

use super::{Path, Place, invalid};
use crate::{aggs::render::java_double, error::IndexError};

/// A longitude and a latitude.
pub(super) type Spot = [f64; 2];

/// The edges of `rings`, each without the last place, which is the first again. `right` is whether the outer edge goes
/// counterclockwise.
///
/// # Errors
///
/// OpenSearch's for edges that touch themselves, enclose nothing, or a hole that is not in the area.
pub(super) fn laid_out(rings: &[Path], right: bool) -> Result<Vec<Vec<Spot>>, IndexError> {
    for ring in rings {
        few_turns(ring)?;
    }
    let mut rings: Vec<Vec<Spot>> = rings.iter().map(|ring| open(ring)).collect();
    if let Some((shell, holes)) = rings.split_first() {
        let shell: HashSet<[u64; 2]> = shell.iter().map(bits).collect();
        let shares = |hole: &Vec<Spot>| {
            let hole: HashSet<[u64; 2]> = hole.iter().map(bits).collect();
            shell.intersection(&hole).count() >= 2
        };
        if holes.iter().any(shares) {
            return Err(IndexError::illegal_argument(
                "Invalid polygon, interior cannot share more than one point with the exterior",
            ));
        }
    }
    let mut moved = false;
    for (index, ring) in rings.iter_mut().enumerate() {
        let is_shell = index == 0;
        let mut clockwise = is_clockwise(ring)?;
        if is_shell {
            let width = width(ring);
            moved = clockwise == right && width > 180.0 && width.total_cmp(&360.0).is_ne();
        }
        if moved {
            for spot in ring.iter_mut().filter(|spot| spot[0] < 0.0) {
                spot[0] += 360.0;
            }
            if is_shell || clockwise != right {
                clockwise = !clockwise;
            }
        }
        distinct(ring, (is_shell != right) != clockwise)?;
        for spot in ring.iter_mut() {
            spot[1] = latitude(spot[1]);
        }
    }
    if let Some((shell, holes)) = rings.split_first() {
        let is_beside = |hole: &Vec<Spot>| hole.first().is_some_and(|spot| !spans(shell, spot[0]));
        if holes.iter().any(is_beside) {
            return Err(invalid("Invalid shape: Hole is not within polygon"));
        }
    }
    Ok(rings)
}

/// The most degrees of longitude, ten times around the Earth: a line is cut each time that it comes around.
const FARTHEST: f64 = 3600.0;

/// Refuses a line or a ring that may go around the Earth many times. OpenSearch cuts it however often that is.
pub(super) fn few_turns(path: &Path) -> Result<(), IndexError> {
    match path.iter().find(|place| place.x.abs() > FARTHEST) {
        Some(place) => Err(IndexError::illegal_argument(format!(
            "invalid longitude {:?}; must be between -{FARTHEST:?} and {FARTHEST:?}",
            place.x
        ))),
        None => Ok(()),
    }
}

fn open(ring: &[Place]) -> Vec<Spot> {
    let spots = ring.iter().map(|place| [place.x, place.y]);
    spots.take(ring.len().saturating_sub(1)).collect()
}

fn bits(spot: &Spot) -> [u64; 2] {
    spot.map(f64::to_bits)
}

/// The pairs of places next to each other in `ring`, the last and the first included.
pub(super) fn edges<T: Copy>(ring: &[T]) -> impl Iterator<Item = (T, T)> + '_ {
    let next = ring.iter().cycle().skip(1);
    ring.iter().copied().zip(next.copied())
}

fn width(ring: &[Spot]) -> f64 {
    let (west, east) = ring
        .iter()
        .fold((f64::MAX, f64::MIN), |(west, east), spot| {
            (west.min(spot[0]), east.max(spot[0]))
        });
    east - west
}

fn spans(ring: &[Spot], x: f64) -> bool {
    edges(ring).any(|([from, _], [to, _])| from.min(to) <= x && x <= from.max(to))
}

/// Whether `ring` goes clockwise: at its southernmost place, the westernmost of those, by the places beside it.
fn is_clockwise(ring: &[Spot]) -> Result<bool, IndexError> {
    let south = |a: &Spot, b: &Spot| a[1].total_cmp(&b[1]).then(a[0].total_cmp(&b[0]));
    let lowest = (0..ring.len()).min_by(|&a, &b| south(&ring[a], &ring[b]));
    let Some(at) = lowest else {
        return Err(IndexError::illegal_argument(
            "at least 4 polygon points required",
        ));
    };
    let [before, here, after] =
        [at + ring.len() - 1, at, at + 1].map(|index| ring[index % ring.len()]);
    let one = (here[0] - before[0]) * (after[1] - before[1]);
    let other = (after[0] - before[0]) * (here[1] - before[1]);
    if (one - other).abs() > 0.0 {
        return Ok(one < other);
    }
    let [x, y] = here.map(java_double);
    Err(invalid(format!(
        "Cannot determine orientation: edges adjacent to ({x},{y}) coincide"
    )))
}

/// Refuses a ring that comes to a place twice. `bare` is how OpenSearch names a place given twice in a row, which depends on
/// the way that it goes through the ring.
fn distinct(ring: &[Spot], bare: bool) -> Result<(), IndexError> {
    if let Some((spot, _)) = edges(ring).find(|(from, to)| bits(from) == bits(to)) {
        let [x, y] = spot.map(java_double);
        let point = format!("POINT ({x} {y})");
        let point = if bare { point } else { format!("({point})") };
        return Err(invalid(format!(
            "Provided shape has duplicate consecutive coordinates at: {point}"
        )));
    }
    let mut seen = HashSet::new();
    match ring.iter().find(|spot| !seen.insert(bits(spot))) {
        Some(spot) => {
            let [x, y] = spot.map(java_double);
            Err(invalid(format!(
                "Self-intersection at or near point [{x},{y}]"
            )))
        }
        None => Ok(()),
    }
}

/// `degrees` brought into range: past a pole it comes down again.
pub(super) fn latitude(degrees: f64) -> f64 {
    let around = super::super::around(degrees);
    if (-90.0..=90.0).contains(&degrees) {
        degrees
    } else if around.abs() > 90.0 {
        180.0_f64.copysign(around) - around
    } else {
        around
    }
}
