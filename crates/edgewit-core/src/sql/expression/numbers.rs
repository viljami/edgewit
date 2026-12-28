//! PPL's functions between numbers and texts (ADR 0415): `tonumber`, `tostring` and, of a time, `strftime`.
//! <https://docs.opensearch.org/3.10/sql-and-ppl/ppl/functions/conversion/>

use super::{
    convert,
    eval::Bad,
    signature::{Function, Gives},
    value::Val,
};
use crate::{java_number, sql::kind::Kind};

mod decimal;
pub(crate) mod strftime;

const SHOWN: &str = "{[WHOLE,STRING]|[DOUBLE,STRING]|[STRING,STRING],[ANY]}";
const TIMED: &str = "{[WHOLE,STRING]|[DOUBLE,STRING]|[TIMESTAMP,STRING]}";

pub const FUNCTIONS: &[Function] = &[
    Function::new(
        &["tonumber"],
        "{[STRING]|[STRING,WHOLE]}",
        Gives::Double,
        |_, args| {
            let text = args[0].text();
            Ok(match args.get(1).and_then(Val::whole).unwrap_or(10) {
                10 if text.contains('.') => java_number::parse_double(&text).map(Val::real).into(),
                10 => java_number::parse_long(&text).into(),
                base => match u32::try_from(base) {
                    Ok(base @ 2..=36) => of_base(&text, base).into(),
                    _ => return Err(Bad::illegal("Base has to be between 2 and 36.")),
                },
            })
        },
    ),
    Function::new(&["tostring"], SHOWN, Gives::Text, |context, args| {
        let Some(format) = args.get(1) else {
            let text = Kind::of_core("STRING").unwrap_or(Kind::Undefined);
            return convert::cast(context, args[0].clone(), &text);
        };
        Ok(decimal::shown(&args[0].java_text(), &format.text()).into())
    }),
    Function::new(&["strftime"], TIMED, Gives::Text, |_, args| {
        Ok(strftime::seconds(&args[0])
            .and_then(|seconds| strftime::shown(seconds, &args[1].text()))
            .into())
    }),
];

/// The whole number that `text` writes in `base`, its low 64 bits where it has more, as Java's `longValue`.
fn of_base(text: &str, base: u32) -> Option<i64> {
    let digits = text.strip_prefix(['+', '-']).unwrap_or(text);
    if digits.is_empty() {
        return None;
    }
    let number = digits.chars().try_fold(0_i64, |number, digit| {
        let digit = i64::from(digit.to_digit(base)?);
        Some(number.wrapping_mul(i64::from(base)).wrapping_add(digit))
    })?;
    Some(if text.starts_with('-') {
        number.wrapping_neg()
    } else {
        number
    })
}

#[cfg(test)]
mod tests;
