//! `Math`, and `Random`-free arithmetic.

use std::cmp::Ordering;

use num_traits::AsPrimitive;

use super::{
    Listed, Native,
    boxed::{least, most},
    given::{double, int},
};
use crate::value::Value;

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.Math",
        has: HAS,
        constants: CONSTANTS,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.StrictMath",
        has: HAS,
        constants: CONSTANTS,
        ..Listed::PLAIN
    },
];

const CONSTANTS: &[(&str, super::Fixed)] = &[
    ("double E", || Value::Double(std::f64::consts::E)),
    ("double PI", || Value::Double(std::f64::consts::PI)),
];

/// Java's -1, 0 or 1.
pub(super) fn whole(of: Ordering) -> i32 {
    match of {
        Ordering::Less => -1,
        Ordering::Equal => 0,
        Ordering::Greater => 1,
    }
}

const HAS: &[(&str, Native)] = &[
    ("static double abs(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.abs()))
    }),
    ("static double acos(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.acos()))
    }),
    ("static double asin(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.asin()))
    }),
    ("static double atan(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.atan()))
    }),
    ("static double atan2(double,double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.atan2(double(of, 1)?)))
    }),
    ("static double cbrt(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.cbrt()))
    }),
    ("static double ceil(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.ceil()))
    }),
    ("static double copySign(double,double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.copysign(double(of, 1)?)))
    }),
    ("static double cos(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.cos()))
    }),
    ("static double cosh(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.cosh()))
    }),
    ("static double exp(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.exp()))
    }),
    ("static double expm1(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.exp_m1()))
    }),
    ("static double floor(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.floor()))
    }),
    ("static double hypot(double,double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.hypot(double(of, 1)?)))
    }),
    ("static double IEEEremainder(double,double)", |_, of| {
        let (of, by) = (double(of, 0)?, double(of, 1)?);
        if of.is_finite() && by.is_infinite() {
            return Ok(Value::Double(of));
        }
        let rest = of % by;
        let (half, is_odd) = (by.abs() / 2.0, ((of / by).trunc() % 2.0).abs() > 0.5);
        let is_over = rest.abs() > half || rest.abs().total_cmp(&half).is_eq() && is_odd;
        let rest = if is_over {
            rest - by.abs().copysign(rest)
        } else {
            rest
        };
        Ok(Value::Double(rest))
    }),
    ("static double log(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.ln()))
    }),
    ("static double log10(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.log10()))
    }),
    ("static double log1p(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.ln_1p()))
    }),
    ("static double max(double,double)", most),
    ("static double min(double,double)", least),
    ("static double nextAfter(double,double)", |_, of| {
        let (of, to) = (double(of, 0)?, double(of, 1)?);
        Ok(Value::Double(match of.partial_cmp(&to) {
            Some(Ordering::Less) => of.next_up(),
            Some(Ordering::Greater) => of.next_down(),
            Some(Ordering::Equal) => to,
            None => f64::NAN,
        }))
    }),
    ("static double nextDown(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.next_down()))
    }),
    ("static double nextUp(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.next_up()))
    }),
    ("static double pow(double,double)", |_, of| {
        let (of, by) = (double(of, 0)?, double(of, 1)?);
        // Java has no number for these, unlike others.
        let is_none = by.is_nan() || by.is_infinite() && of.abs().total_cmp(&1.0).is_eq();
        Ok(Value::Double(if is_none { f64::NAN } else { of.powf(by) }))
    }),
    ("static double random()", |run, _| {
        Ok(Value::Double(run.random()))
    }),
    ("static double rint(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.round_ties_even()))
    }),
    ("static long round(double)", |_, of| {
        let of = double(of, 0)?;
        // What lies between two whole numbers goes up, also below 0.
        let down = of.floor();
        let up = if of - down >= 0.5 { down + 1.0 } else { down };
        Ok(Value::Long(up.as_()))
    }),
    ("static double scalb(double,int)", |_, of| {
        let by = int(of, 1)?.clamp(-2200, 2200);
        let half = by / 2;
        Ok(Value::Double(
            double(of, 0)? * 2_f64.powi(half) * 2_f64.powi(by - half),
        ))
    }),
    ("static double signum(double)", |_, of| {
        let of = double(of, 0)?;
        let is_none = of.is_nan() || of.abs() <= 0.0;
        Ok(Value::Double(if is_none { of } else { of.signum() }))
    }),
    ("static double sin(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.sin()))
    }),
    ("static double sinh(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.sinh()))
    }),
    ("static double sqrt(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.sqrt()))
    }),
    ("static double tan(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.tan()))
    }),
    ("static double tanh(double)", |_, of| {
        Ok(Value::Double(double(of, 0)?.tanh()))
    }),
    ("static double toDegrees(double)", |_, of| {
        Ok(Value::Double(
            double(of, 0)? * (180.0 / std::f64::consts::PI),
        ))
    }),
    ("static double toRadians(double)", |_, of| {
        Ok(Value::Double(
            double(of, 0)? * (std::f64::consts::PI / 180.0),
        ))
    }),
    ("static double ulp(double)", |_, of| {
        let of = double(of, 0)?.abs();
        let is_most = of.is_finite() && of >= f64::MAX;
        let step = if is_most {
            of - of.next_down()
        } else {
            of.next_up() - of
        };
        Ok(Value::Double(if of.is_infinite() { of } else { step }))
    }),
];
