//! Geohashes: names of cells of the Earth's surface, a letter longer for each cell inside another.

use num_traits::AsPrimitive;
use serde_json::Value;

use super::{Point, Refusal};

/// The geohash alphabet.
const BASE32: &[u8] = b"0123456789bcdefghjkmnpqrstuvwxyz";
/// The longest geohash.
pub const LONGEST: usize = 12;
/// The Earth's equator in metres, as OpenSearch's `GeoUtils` has it.
const EQUATOR: f64 = 2.0 * std::f64::consts::PI * 6_378_137.0;
/// The way from pole to pole in metres.
const POLE_TO_POLE: f64 = std::f64::consts::PI * 6_356_752.314_245;

/// The geohash of `length` letters that `point` is in. A coordinate out of range is on the edge.
#[must_use]
pub fn of(point: Point, length: usize) -> String {
    name(number(
        point,
        u8::try_from(length.min(LONGEST)).unwrap_or_default(),
    ))
}

/// The geohash of `length` letters (12 at most) that `point` is in, as the number OpenSearch has for it: 5 bits for each
/// letter, and the length in the last 4.
#[must_use]
pub fn number(point: Point, length: u8) -> i64 {
    // 32 bits of each coordinate, as Lucene stores a point.
    let place = |degrees: f64, range: f64| -> u64 {
        let step = range / 4_294_967_296.0;
        ((degrees / step).floor() + 2_147_483_648.0)
            .clamp(0.0, 4_294_967_295.0)
            .as_()
    };
    let both = spread(place(point.lon, 360.0)) << 1 | spread(place(point.lat, 180.0));
    let letters = both.checked_shr(64 - 5 * u32::from(length)).unwrap_or(0);
    (letters << 4 | u64::from(length)).cast_signed()
}

/// The 32 bits of `place` with a zero before each.
fn spread(place: u64) -> u64 {
    [
        (16, 0x0000_ffff_0000_ffff),
        (8, 0x00ff_00ff_00ff_00ff),
        (4, 0x0f0f_0f0f_0f0f_0f0f),
        (2, 0x3333_3333_3333_3333),
        (1, 0x5555_5555_5555_5555),
    ]
    .into_iter()
    .fold(place, |bits, (by, mask)| (bits << by | bits) & mask)
}

/// The geohash that `number` stands for.
#[must_use]
pub fn name(number: i64) -> String {
    let number = number.cast_unsigned();
    let letters = number >> 4;
    let letter = |place: u64| {
        let index = usize::try_from(letters >> (5 * place) & 31).unwrap_or_default();
        char::from(BASE32[index])
    };
    (0..number & 15).rev().map(letter).collect()
}

/// The cells around the one named `hash`: up to eight, fewer at a pole.
#[must_use]
pub fn neighbours(hash: &str) -> Vec<String> {
    let Some((x, y)) = place(hash) else {
        return Vec::new();
    };
    let (x_bits, y_bits) = bits(hash.len());
    let (columns, rows) = (1_i64 << x_bits, 1_i64 << y_bits);
    let around = (-1..=1).flat_map(|down| (-1..=1).map(move |right| (right, down)));
    let cells = around
        .filter(|cell| *cell != (0, 0))
        .filter_map(|(right, down)| {
            let y = y + down;
            let x = (x + right).rem_euclid(columns);
            (0..rows).contains(&y).then(|| named(x, y, hash.len()))
        });
    cells.collect()
}

/// How many letters a geohash needs for a cell of `metres`, as OpenSearch reckons it: there may be none as long.
#[must_use]
pub fn length_for(metres: f64) -> usize {
    if metres == 0.0 {
        return 24;
    }
    let width = metres / (1.0 + POLE_TO_POLE / EQUATOR);
    let parts = (EQUATOR / width).ceil();
    // Each letter has 5 bits: 3 of one coordinate and 2 of the other, in turn.
    let bits = parts.log2().ceil();
    let letters = |bits: f64| {
        let full = (bits / 5.0).floor();
        let left = bits - full * 5.0;
        let more = |from: f64| if left > from { 1.0 } else { 0.0 };
        2.0 * full + more(0.0) + more(3.0)
    };
    if parts <= 1.0 {
        1
    } else {
        usize::try_from(whole(letters(bits))).unwrap_or(LONGEST)
    }
}

/// How many metres a cell with a name of `length` letters is from corner to corner.
#[must_use]
pub fn diagonal(length: usize) -> f64 {
    let (x_bits, y_bits) = bits(length);
    let part = |whole: f64, bits: u32| whole / 2.0_f64.powi(bits.cast_signed());
    part(EQUATOR, x_bits).hypot(part(POLE_TO_POLE, y_bits))
}

/// How many bits of the longitude and of the latitude a geohash has.
fn bits(length: usize) -> (u32, u32) {
    let bits = u32::try_from(length * 5).unwrap_or(u32::MAX);
    (bits.div_ceil(2), bits / 2)
}

/// The geohash of the cell in column `x` and row `y`.
fn named(x: i64, y: i64, length: usize) -> String {
    let (mut x_left, mut y_left) = bits(length);
    let mut is_x = true;
    let mut letter = || {
        let mut index = 0;
        for _ in 0..5 {
            let (from, left) = if is_x {
                (x, &mut x_left)
            } else {
                (y, &mut y_left)
            };
            *left -= 1;
            index = index << 1 | usize::from(from >> *left & 1 == 1);
            is_x = !is_x;
        }
        char::from(BASE32[index])
    };
    (0..length).map(|_| letter()).collect()
}

/// The column and the row of the cell named `hash`.
fn place(hash: &str) -> Option<(i64, i64)> {
    let (mut x, mut y, mut is_x) = (0, 0, true);
    for symbol in hash.bytes() {
        let index = BASE32.iter().position(|known| *known == symbol)?;
        for bit in (0..5).rev() {
            let to = if is_x { &mut x } else { &mut y };
            *to = *to << 1 | i64::from(index >> bit & 1 == 1);
            is_x = !is_x;
        }
    }
    Some((x, y))
}

/// A whole number of at most 32 bits.
fn whole(number: f64) -> i64 {
    format!("{number:.0}").parse().unwrap_or(0)
}

/// The place that the geohash `text` stands for: the south-west corner of its cell.
///
/// # Errors
///
/// [`Refusal::Malformed`] in OpenSearch's words.
pub fn corner(text: &str) -> Result<Point, Refusal> {
    let [lat, lon] = cell(text)?;
    Ok(Point {
        lat: lat.0,
        lon: lon.0,
    })
}

/// The north-east corner of the cell when `value` is a geohash, as text or as `{"geohash": …}`.
#[must_use]
pub fn far_corner(value: &Value) -> Option<Point> {
    let text = value.get("geohash").unwrap_or(value).as_str()?;
    let [lat, lon] = cell(text.trim()).ok()?;
    Some(Point {
        lat: lat.1,
        lon: lon.1,
    })
}

/// The latitudes and longitudes of a geohash cell.
fn cell(text: &str) -> Result<[(f64, f64); 2], Refusal> {
    if text.is_empty() {
        return Err(Refusal::Malformed("empty geohash".to_owned()));
    }
    if text.len() > LONGEST {
        return Err(Refusal::Malformed(format!("unsupported geohash [{text}]")));
    }
    let (mut lat, mut lon) = ((-90.0_f64, 90.0_f64), (-180.0_f64, 180.0_f64));
    let mut even = true;
    for symbol in text.bytes() {
        let index = BASE32
            .iter()
            .position(|known| *known == symbol.to_ascii_lowercase())
            .ok_or_else(|| {
                Refusal::Malformed(format!(
                    "unsupported symbol [{}] in geohash [{text}]",
                    char::from(symbol)
                ))
            })?;
        for bit in (0..5).rev() {
            let range = if even { &mut lon } else { &mut lat };
            let middle = f64::midpoint(range.0, range.1);
            if index >> bit & 1 == 1 {
                range.0 = middle;
            } else {
                range.1 = middle;
            }
            even = !even;
        }
    }
    Ok([lat, lon])
}

#[cfg(test)]
mod tests;
