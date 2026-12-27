//! The functions that an expression can call.

/// The mean radius of the earth in meters, as Lucene has it.
const EARTH: f64 = 6_371_008.771_4;

/// A function and what it is called with.
#[derive(Debug, Clone, Copy)]
pub(super) struct Function {
    name: &'static str,
    of: Of,
}

#[derive(Debug, Clone, Copy)]
enum Of {
    One(fn(f64) -> f64),
    Two(fn(f64, f64) -> f64),
    Four(fn([f64; 4]) -> f64),
}

/// Names are unique, and functions cannot be compared.
impl PartialEq for Function {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

const ALL: [Function; 25] = [
    one("abs", f64::abs),
    one("acos", f64::acos),
    one("acosh", f64::acosh),
    one("asin", f64::asin),
    one("asinh", f64::asinh),
    one("atan", f64::atan),
    two("atan2", f64::atan2),
    one("atanh", f64::atanh),
    one("ceil", f64::ceil),
    one("cos", f64::cos),
    one("cosh", f64::cosh),
    one("exp", f64::exp),
    one("floor", f64::floor),
    Function {
        name: "haversinMeters",
        of: Of::Four(meters),
    },
    one("ln", f64::ln),
    one("log10", f64::log10),
    two("logn", |base, value| value.ln() / base.ln()),
    two("max", |a, b| {
        if a.is_nan() || b.is_nan() {
            f64::NAN
        } else {
            a.max(b)
        }
    }),
    two("min", |a, b| {
        if a.is_nan() || b.is_nan() {
            f64::NAN
        } else {
            a.min(b)
        }
    }),
    two("pow", f64::powf),
    one("sin", f64::sin),
    one("sinh", f64::sinh),
    one("sqrt", f64::sqrt),
    one("tan", f64::tan),
    one("tanh", f64::tanh),
];

const fn one(name: &'static str, of: fn(f64) -> f64) -> Function {
    Function {
        name,
        of: Of::One(of),
    }
}

const fn two(name: &'static str, of: fn(f64, f64) -> f64) -> Function {
    Function {
        name,
        of: Of::Two(of),
    }
}

/// How far two places are from each other: the latitude and longitude of one, then those of the other.
fn meters([lat, lon, other_lat, other_lon]: [f64; 4]) -> f64 {
    let (a, b) = (lat.to_radians(), other_lat.to_radians());
    let along = 1.0 - (a - b).cos();
    let across = 1.0 - (lon - other_lon).to_radians().cos();
    let bow = along + a.cos() * b.cos() * across;
    2.0 * EARTH * (bow * 0.5).sqrt().min(1.0).asin()
}

impl Function {
    pub fn find(name: &str) -> Option<Self> {
        ALL.into_iter().find(|function| function.name == name)
    }

    /// How many values it is called with.
    pub fn arity(&self) -> usize {
        match self.of {
            Of::One(_) => 1,
            Of::Two(_) => 2,
            Of::Four(_) => 4,
        }
    }

    /// What it gives for `values`, of which there are [`Function::arity`].
    pub fn value(&self, values: &[f64]) -> f64 {
        match (self.of, values) {
            (Of::One(of), &[a]) => of(a),
            (Of::Two(of), &[a, b]) => of(a, b),
            (Of::Four(of), &[a, b, c, d]) => of([a, b, c, d]),
            _ => f64::NAN,
        }
    }
}
