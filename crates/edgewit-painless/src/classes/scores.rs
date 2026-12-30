//! What only scripts that give a score have: functions without a class, and the explanation of a score.
//!
//! What needs to know the document or how OpenSearch reads dates and distances is done by whoever runs the script
//! ([`Limits::help`](crate::run::Limits)).

use super::{
    Done, Listed, Native,
    given::{double, nothing},
};
use crate::value::Value;

/// The class of the functions.
pub(super) const FUNCTIONS: &str = "org.opensearch.script.ScoreScriptUtils";

const SCORE: super::Library = Some("score");

pub(super) const CLASSES: &[Listed] = &[
    Listed {
        name: FUNCTIONS,
        within: SCORE,
        has: SCORES,
        ..Listed::PLAIN
    },
    Listed {
        name: EXPLANATION,
        within: SCORE,
        has: &[("void set(String)", |run, of| {
            run.help("explain", &of[1..])?;
            Ok(nothing())
        })],
        ..Listed::PLAIN
    },
];

/// The class of `explanation`.
pub const EXPLANATION: &str = "org.opensearch.script.ScoreScript.ExplanationHolder";

const SCORES: &[(&str, Native)] = &[
    ("static double saturation(double,double)", |_, of| {
        let (value, half) = (double(of, 0)?, double(of, 1)?);
        Ok(Value::Double(value / (half + value)))
    }),
    ("static double sigmoid(double,double,double)", |_, of| {
        let (value, half, by) = (double(of, 0)?, double(of, 1)?, double(of, 2)?);
        let value = value.powf(by);
        Ok(Value::Double(value / (half.powf(by) + value)))
    }),
    (
        "static double decayNumericLinear(double,double,double,double,double)",
        |_, of| decayed(of, linear),
    ),
    (
        "static double decayNumericExp(double,double,double,double,double)",
        |_, of| decayed(of, exponential),
    ),
    (
        "static double decayNumericGauss(double,double,double,double,double)",
        |_, of| decayed(of, gaussian),
    ),
    ("static int termFreq(String,String)", |run, of| {
        run.help("termFreq", of)
    }),
    ("static long totalTermFreq(String,String)", |run, of| {
        run.help("totalTermFreq", of)
    }),
    ("static long sumTotalTermFreq(String)", |run, of| {
        run.help("sumTotalTermFreq", of)
    }),
    ("static double randomScore(int)", |run, of| {
        run.help("randomScore", of)
    }),
    ("static double randomScore(int,String)", |run, of| {
        run.help("randomScore", of)
    }),
    (
        "static double decayGeoLinear(String,String,String,double,org.opensearch.common.geo.GeoPoint)",
        |run, of| far(run.help("pointsApart", of)?, of, linear),
    ),
    (
        "static double decayGeoExp(String,String,String,double,org.opensearch.common.geo.GeoPoint)",
        |run, of| far(run.help("pointsApart", of)?, of, exponential),
    ),
    (
        "static double decayGeoGauss(String,String,String,double,org.opensearch.common.geo.GeoPoint)",
        |run, of| far(run.help("pointsApart", of)?, of, gaussian),
    ),
    (
        "static double decayDateLinear(String,String,String,double,ZonedDateTime)",
        |run, of| far(run.help("datesApart", of)?, of, linear),
    ),
    (
        "static double decayDateExp(String,String,String,double,ZonedDateTime)",
        |run, of| far(run.help("datesApart", of)?, of, exponential),
    ),
    (
        "static double decayDateGauss(String,String,String,double,ZonedDateTime)",
        |run, of| far(run.help("datesApart", of)?, of, gaussian),
    ),
];

/// How a score falls with the distance: at `scale` it is `decay`.
type Falls = fn(distance: f64, scale: f64, decay: f64) -> f64;

fn linear(distance: f64, scale: f64, decay: f64) -> f64 {
    let whole = scale / (1.0 - decay);
    java_max(0.0, (whole - distance) / whole)
}

fn exponential(distance: f64, scale: f64, decay: f64) -> f64 {
    (decay.ln() / scale * distance).exp()
}

fn gaussian(distance: f64, scale: f64, decay: f64) -> f64 {
    let whole = 0.5 * scale.powi(2) / decay.ln();
    (0.5 * distance.powi(2) / whole).exp()
}

/// Java's `Math.max`: what is no number stays none.
fn java_max(one: f64, two: f64) -> f64 {
    if two.is_nan() { two } else { one.max(two) }
}

/// The origin, the scale, the offset and the decay, and the number to look at.
fn decayed(of: &[Value], falls: Falls) -> Done {
    let (origin, scale, offset) = (double(of, 0)?, double(of, 1)?, double(of, 2)?);
    let distance = java_max(0.0, (double(of, 4)? - origin).abs() - offset);
    Ok(Value::Double(falls(distance, scale, double(of, 3)?)))
}

/// `apart` is the distance beyond the offset, and the scale.
fn far(apart: Value, of: &[Value], falls: Falls) -> Done {
    let apart = super::given::items(&[apart], 0)?;
    let (distance, scale) = (double(&apart, 0)?, double(&apart, 1)?);
    Ok(Value::Double(falls(distance, scale, double(of, 3)?)))
}
