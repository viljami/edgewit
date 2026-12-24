//! The mathematical functions.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/#mathematical>

use super::{
    Arith, Dialect,
    convert::not_a_number,
    eval::{Bad, Context, arith},
    signature::{Function, Gives, NUMBER, NUMBERS},
    value::Val,
};

const ROUNDED: &str = "{[INTEGER],[LONG],[FLOAT],[DOUBLE],[INTEGER,INTEGER],[LONG,INTEGER],[FLOAT,INTEGER],\
                       [DOUBLE,INTEGER]}";
const TRUNCATED: &str = "{[INTEGER,INTEGER],[LONG,INTEGER],[FLOAT,INTEGER],[DOUBLE,INTEGER]}";
const LOGARITHM: &str = "{[BYTE],[SHORT],[INTEGER],[LONG],[FLOAT],[DOUBLE],[DOUBLE,DOUBLE]}";
const ARC: &str = "{[DOUBLE],[BYTE,BYTE],[SHORT,SHORT],[INTEGER,INTEGER],[LONG,LONG],[FLOAT,FLOAT],[DOUBLE,DOUBLE]}";
const BASED: &str = "{[STRING,INTEGER,INTEGER],[INTEGER,INTEGER,INTEGER]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(&["abs"], NUMBER, Gives::Argument, |_, args| {
        Ok(match args[0] {
            Val::Whole(whole) => whole.saturating_abs().into(),
            _ => real(args, f64::abs),
        })
    }),
    Function::new(
        &["ceil", "ceiling"],
        NUMBER,
        Gives::Whole,
        |context, args| Ok(cut(context, args, f64::ceil)),
    ),
    Function::new(&["floor"], NUMBER, Gives::Whole, |context, args| {
        Ok(cut(context, args, f64::floor))
    }),
    Function::new(&["round"], ROUNDED, Gives::Rounded, |_, args| {
        Ok(places(args, f64::round))
    }),
    Function::new(&["truncate"], TRUNCATED, Gives::Rounded, |_, args| {
        Ok(places(args, f64::trunc))
    }),
    Function::new(&["rint"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, f64::round_ties_even))
    }),
    Function::new(&["sign", "signum"], NUMBER, Gives::Sign, |context, args| {
        let sign = real(
            args,
            |number| {
                if number == 0.0 { 0.0 } else { number.signum() }
            },
        );
        Ok(match (&args[0], context.dialect) {
            (Val::Real(_), Dialect::Ppl) => sign,
            _ => sign.whole().into(),
        })
    }),
    Function::new(&["sqrt"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, f64::sqrt))
    }),
    Function::new(&["cbrt"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::cbrt))
    }),
    Function::new(&["exp"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, f64::exp))
    }),
    Function::new(&["expm1"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::expm1))
    }),
    Function::new(&["ln"], NUMBER, Gives::Double, |context, args| {
        logarithm(context, args, libm::log)
    }),
    Function::new(&["log2"], NUMBER, Gives::Double, |context, args| {
        logarithm(context, args, libm::log2)
    }),
    Function::new(&["log10"], NUMBER, Gives::Double, |context, args| {
        logarithm(context, args, libm::log10)
    }),
    Function::new(&["log"], LOGARITHM, Gives::Double, |context, args| {
        let first = logarithm(context, args, libm::log)?;
        let Some(exponent) = args.get(1) else {
            return Ok(first);
        };
        let second = logarithm(context, std::slice::from_ref(exponent), libm::log)?;
        arith(Arith::Div, &second, &first)
    }),
    Function::new(&["pow", "power"], NUMBERS, Gives::Double, |_, args| {
        Ok(both(args, libm::pow))
    }),
    Function::new(
        &["mod", "modulus"],
        NUMBERS,
        Gives::Argument,
        |context, args| {
            let rest = arith(Arith::Rem, &args[0], &args[1])?;
            // SQL's remainder has the divisor's sign, PPL's the dividend's.
            let other =
                |left: f64, right: f64| (left < 0.0 && right > 0.0) || (left > 0.0 && right < 0.0);
            match (rest.number(), args[1].number()) {
                (Some(left), Some(right))
                    if context.dialect == Dialect::Sql && other(left, right) =>
                {
                    arith(Arith::Add, &rest, &args[1])
                }
                _ => Ok(rest),
            }
        },
    ),
    Function::new(&["add"], NUMBERS, Gives::Sum, |_, args| {
        arith(Arith::Add, &args[0], &args[1])
    }),
    Function::new(&["subtract"], NUMBERS, Gives::Sum, |_, args| {
        arith(Arith::Sub, &args[0], &args[1])
    }),
    Function::new(&["multiply"], NUMBERS, Gives::Sum, |_, args| {
        arith(Arith::Mul, &args[0], &args[1])
    }),
    Function::new(&["divide"], NUMBERS, Gives::Argument, |_, args| {
        arith(Arith::Div, &args[0], &args[1])
    }),
    Function::new(&["sin"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::sin))
    }),
    Function::new(&["cos"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::cos))
    }),
    Function::new(&["tan"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::tan))
    }),
    Function::new(&["cot"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, |angle| libm::tan(angle).recip()))
    }),
    Function::new(&["asin"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::asin))
    }),
    Function::new(&["acos"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::acos))
    }),
    Function::new(&["atan"], ARC, Gives::Double, |_, args| {
        Ok(if args.len() == 2 {
            both(args, libm::atan2)
        } else {
            real(args, libm::atan)
        })
    }),
    Function::new(&["atan2"], NUMBERS, Gives::Double, |_, args| {
        Ok(both(args, libm::atan2))
    }),
    Function::new(&["sinh"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::sinh))
    }),
    Function::new(&["cosh"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, libm::cosh))
    }),
    Function::new(&["degrees"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, f64::to_degrees))
    }),
    Function::new(&["radians"], NUMBER, Gives::Double, |_, args| {
        Ok(real(args, f64::to_radians))
    }),
    Function::new(&["pi"], "{[]}", Gives::Double, |_, _| {
        Ok(Val::Real(std::f64::consts::PI))
    }),
    Function::new(&["e"], "{[]}", Gives::Double, |_, _| {
        Ok(Val::Real(std::f64::consts::E))
    }),
    Function::new(&["rand"], "{[],[INTEGER]}", Gives::Float, |_, args| {
        let seed = args.first().and_then(Val::whole).unwrap_or_else(|| {
            getrandom::u64()
                .map(u64::to_ne_bytes)
                .map_or(0, i64::from_ne_bytes)
        });
        Ok(Val::Real(random(seed)))
    }),
    Function::new(&["conv"], BASED, Gives::Text, |_, args| {
        let text = args[0].text();
        let base = |at: usize| {
            args[at]
                .whole()
                .and_then(|base| u32::try_from(base).ok())
                .unwrap_or_default()
        };
        based(&text, base(1), base(2))
            .map(Val::Text)
            .ok_or_else(|| not_a_number(&text))
    }),
    Function::new(&["crc32"], "{[STRING]}", Gives::Long, |_, args| {
        Ok(i64::from(crc32fast::hash(args[0].text().as_bytes())).into())
    }),
];

/// `function` of the number given.
fn real(args: &[Val], function: impl Fn(f64) -> f64) -> Val {
    args[0]
        .number()
        .map_or(Val::Null, |number| Val::real(function(number)))
}

/// `function` of the two numbers given.
fn both(args: &[Val], function: impl Fn(f64, f64) -> f64) -> Val {
    match (args[0].number(), args[1].number()) {
        (Some(left), Some(right)) => Val::real(function(left, right)),
        _ => Val::Null,
    }
}

/// The whole number next to the one given: whole in SQL, in PPL a fraction still.
fn cut(context: &Context, args: &[Val], function: impl Fn(f64) -> f64) -> Val {
    match (&args[0], context.dialect) {
        (Val::Whole(whole), _) => (*whole).into(),
        (_, Dialect::Sql) => real(args, function).whole().into(),
        (_, Dialect::Ppl) => real(args, function),
    }
}

/// The number given cut by `function` to as many decimals as the second argument says, to tens where it is negative.
fn places(args: &[Val], function: impl Fn(f64) -> f64) -> Val {
    let places = args.get(1).and_then(Val::whole).unwrap_or_default();
    let places = i32::try_from(places.clamp(-400, 400)).unwrap_or_default();
    match args[0] {
        Val::Whole(whole) if places >= 0 => whole.into(),
        Val::Whole(_) => {
            let scale = 10_f64.powi(-places);
            real(args, |number| function(number / scale) * scale)
                .whole()
                .into()
        }
        _ if places > 300 => args[0].clone(),
        _ => {
            let scale = 10_f64.powi(places);
            real(args, |number| {
                let scaled = number * scale;
                if scaled.is_finite() {
                    function(scaled) / scale
                } else {
                    number
                }
            })
        }
    }
}

/// A logarithm: of nothing below or at 0, `NULL` in SQL and an error in PPL.
fn logarithm(context: &Context, args: &[Val], function: impl Fn(f64) -> f64) -> Result<Val, Bad> {
    if context.dialect == Dialect::Ppl && args[0].number().is_some_and(|number| number <= 0.0) {
        return Err(Bad {
            kind: "IllegalArgumentException",
            message: "Cannot take logarithm of zero or negative number".to_owned(),
        });
    }
    Ok(real(args, function))
}

/// The first `float` Java's `Random` gives after `seed`.
fn random(seed: i64) -> f64 {
    const STEP: u64 = 0x5_DEEC_E66D;
    const MASK: u64 = (1 << 48) - 1;
    let state = (u64::from_ne_bytes(seed.to_ne_bytes()) ^ STEP) & MASK;
    let next = state.wrapping_mul(STEP).wrapping_add(11) & MASK;
    let bits = u32::try_from(next >> 24).unwrap_or_default();
    f64::from(bits) / f64::from(1_u32 << 24)
}

/// The whole number `text` writes in the base `from`, in the base `to`; bases are from 2 to 36.
fn based(text: &str, from: u32, to: u32) -> Option<String> {
    ((2..=36).contains(&from) && (2..=36).contains(&to)).then_some(())?;
    let number = i64::from_str_radix(text, from).ok()?;
    let mut left = number.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(left % u64::from(to)).unwrap_or_default();
        digits.push(char::from_digit(digit, to)?);
        left /= u64::from(to);
        if left == 0 {
            break;
        }
    }
    if number < 0 {
        digits.push('-');
    }
    Some(digits.into_iter().rev().collect())
}

#[cfg(test)]
mod tests;
