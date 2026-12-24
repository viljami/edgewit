//! Distances on the globe to the last digit of Lucene's, which reads cosines and arcsines from tables.
//! <https://github.com/apache/lucene/blob/releases/lucene/10.3.0/lucene/core/src/java/org/apache/lucene/util/SloppyMath.java>

use std::{
    f64::consts::{FRAC_PI_2, PI},
    sync::LazyLock,
};

use num_traits::AsPrimitive;

use super::EARTH_RADIUS;

/// The great-circle distance in metres between two places in degrees: 0 below some centimetres.
pub(super) fn metres((lat1, lon1): (f64, f64), (lat2, lon2): (f64, f64)) -> f64 {
    let (x1, x2) = (lat1.to_radians(), lat2.to_radians());
    let h1 = 1.0 - cos(x1 - x2);
    let h2 = 1.0 - cos((lon1 - lon2).to_radians());
    let h = h1 + cos(x1) * cos(x2) * h2;
    // The last bits would order places that are equally far.
    let h = f64::from_bits(h.to_bits() & !7);
    EARTH_RADIUS * 2.0 * asin((h * 0.5).sqrt().min(1.0))
}

/// How many angles of a full turn the tables have.
const TURN: u32 = 1 << 11;
/// How many sines `ARCS` has, but for 0.
const SINES: u32 = 1 << 13;
/// Half of pi in two parts, whose first has zeros at its end.
const HALF_PI: (f64, f64) = (
    f64::from_bits(0x3FF9_21FB_5440_0000),
    f64::from_bits(0x3DD0_B461_1A62_6331),
);

/// Sine and cosine of each angle, and the arcsine of each sine with its derivatives, each divided by the factorial of
/// its order.
struct Tables {
    /// From one angle to the next, in two parts.
    step: (f64, f64),
    /// How many steps one radian has.
    steps: f64,
    angles: Vec<(f64, f64)>,
    /// The largest sine with an arc in the table.
    last: f64,
    arcs: Vec<[f64; 5]>,
}

static TABLES: LazyLock<Tables> = LazyLock::new(|| {
    let turn = f64::from(TURN);
    let step = (4.0 * HALF_PI.0 / turn, 4.0 * HALF_PI.1 / turn);
    let angles = (0..TURN).map(|at| {
        let angle = f64::from(at) * step.0 + f64::from(at) * step.1;
        // Where the sine or the cosine is 0, it is no more than that.
        match at {
            _ if at % (TURN / 2) == 0 => (0.0, libm::cos(angle)),
            _ if at % (TURN / 4) == 0 => (libm::sin(angle), 0.0),
            _ => (libm::sin(angle), libm::cos(angle)),
        }
    });
    let last = libm::sin(73.0_f64.to_radians());
    Tables {
        step,
        steps: 1.0 / (step.0 + step.1),
        angles: angles.collect(),
        last,
        arcs: (0..=SINES)
            .map(|at| arc(f64::from(at) * (last / f64::from(SINES))))
            .collect(),
    }
});

/// The arcsine of `x` and its derivatives, as [`Tables`] has them.
fn arc(x: f64) -> [f64; 5] {
    let whole = 1.0 / (1.0 - x * x);
    let first = whole.sqrt();
    let second = first * whole;
    let third = second * whole;
    let fourth = third * whole;
    [
        libm::asin(x),
        first,
        (x * second) * (1.0 / 2.0),
        ((1.0 + 2.0 * x * x) * third) * (1.0 / 6.0),
        ((5.0 + 2.0 * x * (2.0 + x * (5.0 - 2.0 * x))) * fourth) * (1.0 / 24.0),
    ]
}

/// The cosine of `angle`, which is at most some turns.
fn cos(angle: f64) -> f64 {
    let angle = angle.abs();
    let tables = &*TABLES;
    let index: u32 = (angle * tables.steps + 0.5).as_();
    let delta = (angle - f64::from(index) * tables.step.0) - f64::from(index) * tables.step.1;
    let place: usize = (index % TURN).as_();
    let (sin, cos) = tables.angles[place];
    cos + delta
        * (-sin
            + delta
                * (-cos * (1.0 / 2.0) + delta * (sin * (1.0 / 6.0) + delta * cos * (1.0 / 24.0))))
}

/// The arcsine of `sine`, from 0 to 1.
fn asin(sine: f64) -> f64 {
    let tables = &*TABLES;
    if sine > tables.last {
        return steep(sine);
    }
    let step = tables.last / f64::from(SINES);
    let index: u32 = (sine * (1.0 / step) + 0.5).as_();
    let delta = sine - f64::from(index) * step;
    let place: usize = index.as_();
    let [arc, first, second, third, fourth] = tables.arcs[place];
    arc + delta * (first + delta * (second + delta * (third + delta * fourth)))
}

/// The arcsine of a `sine` near 1, as in Sun's fdlibm.
fn steep(sine: f64) -> f64 {
    const P: [f64; 6] = [
        f64::from_bits(0x3FC5_5555_5555_5555),
        f64::from_bits(0xBFD4_D612_03EB_6F7D),
        f64::from_bits(0x3FC9_C155_0E88_4455),
        f64::from_bits(0xBFA4_8228_B568_8F3B),
        f64::from_bits(0x3F49_EFE0_7501_B288),
        f64::from_bits(0x3F02_3DE1_0DFD_F709),
    ];
    const Q: [f64; 5] = [
        1.0,
        f64::from_bits(0xC003_3A27_1C8A_2D4B),
        f64::from_bits(0x4000_2AE5_9C59_8AC8),
        f64::from_bits(0xBFE6_066C_1B8D_0159),
        f64::from_bits(0x3FB3_B8C5_B12E_9282),
    ];
    if sine >= 1.0 {
        return PI / 2.0;
    }
    let t = (1.0 - sine) * 0.5;
    let polynomial = |parts: &[f64]| {
        parts
            .iter()
            .rev()
            .copied()
            .reduce(|sum, part| part + t * sum)
    };
    let p = t * polynomial(&P).unwrap_or_default();
    let q = polynomial(&Q).unwrap_or_default();
    let root = t.sqrt();
    let half = root + root * (p / q);
    FRAC_PI_2 - ((half + half) - f64::from_bits(0x3C91_A626_3314_5C07))
}

#[cfg(test)]
mod tests;
