//! Geohashes: names of cells of the Earth's surface, a letter longer for each cell inside another.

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
    // 32 bits of each coordinate, as Lucene stores a point.
    let place = |degrees: f64, range: f64| {
        let step = range / 4_294_967_296.0;
        ((degrees / step).floor() + 2_147_483_648.0).clamp(0.0, 4_294_967_295.0)
    };
    let length = length.min(LONGEST);
    let (x_bits, y_bits) = bits(length);
    let cell = |place: f64, bits: u32| whole((place / f64::from(1_u32 << (32 - bits))).floor());
    let x = if x_bits == 0 {
        0
    } else {
        cell(place(point.lon, 360.0), x_bits)
    };
    let y = if y_bits == 0 {
        0
    } else {
        cell(place(point.lat, 180.0), y_bits)
    };
    named(x, y, length)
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

/// The south-west corner of the cell when `text` is a geohash, which a `missing` value means by one.
#[must_use]
pub fn corner(text: &str) -> Option<Point> {
    let [lat, lon] = cell(text).ok()?;
    Some(Point {
        lat: lat.0,
        lon: lon.0,
    })
}

/// The centre of a geohash cell.
///
/// # Errors
///
/// [`Refusal::Malformed`] in OpenSearch's words.
pub fn centre(text: &str) -> Result<Point, Refusal> {
    let [lat, lon] = cell(text)?;
    Ok(Point {
        lat: f64::midpoint(lat.0, lat.1),
        lon: f64::midpoint(lon.0, lon.1),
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
