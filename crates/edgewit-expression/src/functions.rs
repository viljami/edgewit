//! The functions of expressions, which are those of Java's `Math` and some of Lucene's.

/// A function by how many numbers it takes.
#[derive(Debug, Clone, Copy)]
pub enum Function {
    One(fn(f64) -> f64),
    Two(fn(f64, f64) -> f64),
    /// The distance between two places on the globe, times this.
    Distance(f64),
}

impl Function {
    pub fn takes(self) -> usize {
        match self {
            Self::One(_) => 1,
            Self::Two(_) => 2,
            Self::Distance(_) => 4,
        }
    }
}

pub fn named(name: &str) -> Option<Function> {
    Some(match name {
        "abs" => Function::One(f64::abs),
        "acos" => Function::One(f64::acos),
        "acosh" => Function::One(|x| ((x * x - 1.0).sqrt() + x).ln()),
        "asin" => Function::One(f64::asin),
        "asinh" => Function::One(|x| {
            let of = x.abs();
            ((of * of + 1.0).sqrt() + of).ln().copysign(x)
        }),
        "atan" => Function::One(f64::atan),
        "atan2" => Function::Two(f64::atan2),
        "atanh" => Function::One(|x| {
            let of = x.abs();
            let half = 0.5 * ((1.0 + of) / (1.0 - of)).ln();
            if half.is_nan() {
                half
            } else {
                half.copysign(x)
            }
        }),
        "ceil" => Function::One(f64::ceil),
        "cos" => Function::One(f64::cos),
        "cosh" => Function::One(f64::cosh),
        "exp" => Function::One(f64::exp),
        "floor" => Function::One(f64::floor),
        "haversin" => Function::Distance(1.0 / 1000.0),
        "haversinMeters" => Function::Distance(1.0),
        "ln" => Function::One(f64::ln),
        "log10" => Function::One(f64::log10),
        "logn" => Function::Two(|base, x| x.ln() / base.ln()),
        "max" => Function::Two(most),
        "min" => Function::Two(|a, b| -most(-a, -b)),
        "pow" => Function::Two(power),
        "sin" => Function::One(f64::sin),
        "sinh" => Function::One(f64::sinh),
        "sqrt" => Function::One(f64::sqrt),
        "tan" => Function::One(f64::tan),
        "tanh" => Function::One(f64::tanh),
        _ => return None,
    })
}

/// The larger one. What is not a number wins, and 0 is larger than -0.
fn most(a: f64, b: f64) -> f64 {
    match a.partial_cmp(&b) {
        None => f64::NAN,
        Some(_) if a.total_cmp(&b).is_lt() => b,
        Some(_) => a,
    }
}

/// In Java 1 to a power that is no number, or without end, is no number.
fn power(base: f64, power: f64) -> f64 {
    let is_known =
        power.is_finite() || (!power.is_nan() && base.abs().to_bits() != 1.0_f64.to_bits());
    if is_known { base.powf(power) } else { f64::NAN }
}
