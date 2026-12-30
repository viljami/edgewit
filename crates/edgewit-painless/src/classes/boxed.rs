//! The classes of numbers.

use super::{
    Done, Listed, Native,
    given::{double, int, is, long, text},
    math::whole,
};
use crate::{
    fault::{Fault, null, thrown},
    run::Run,
    types::Num,
    value::{Value, compare, hash, show, show_double, show_float},
};

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.Number",
        has: &[
            ("byte byteValue()", |_, of| Ok(of[0].number_as(Num::Byte))),
            (
                "short shortValue()",
                |_, of| Ok(of[0].number_as(Num::Short)),
            ),
            ("int intValue()", |_, of| Ok(of[0].number_as(Num::Int))),
            ("long longValue()", |_, of| Ok(of[0].number_as(Num::Long))),
            (
                "float floatValue()",
                |_, of| Ok(of[0].number_as(Num::Float)),
            ),
            ("double doubleValue()", |_, of| {
                Ok(of[0].number_as(Num::Double))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Byte",
        is: &["Number", "Comparable", "Object"],
        has: &[
            ("static int compare(byte,byte)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("int compareTo(Byte)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("static int hashCode(byte)", HASHED),
            ("static byte parseByte(String)", |_, of| {
                narrow(of, Num::Byte)
            }),
            ("static byte parseByte(String,int)", |_, of| {
                narrow(of, Num::Byte)
            }),
            ("static String toString(byte)", SHOWN),
            ("static int toUnsignedInt(byte)", |_, of| {
                Ok(Value::Int(int(of, 0)? & 0xff))
            }),
            ("static long toUnsignedLong(byte)", |_, of| {
                Ok(Value::Long(long(of, 0)? & 0xff))
            }),
            ("static Byte valueOf(byte)", SAME),
            ("static Byte valueOf(String,int)", |_, of| {
                narrow(of, Num::Byte)
            }),
        ],
        constants: &[
            ("int BYTES", || Value::Int(1)),
            ("byte MAX_VALUE", || Value::Byte(i8::MAX)),
            ("byte MIN_VALUE", || Value::Byte(i8::MIN)),
            ("int SIZE", || Value::Int(8)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Short",
        is: &["Number", "Comparable", "Object"],
        has: &[
            ("static int compare(short,short)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("int compareTo(Short)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("static int hashCode(short)", HASHED),
            ("static short parseShort(String)", |_, of| {
                narrow(of, Num::Short)
            }),
            ("static short parseShort(String,int)", |_, of| {
                narrow(of, Num::Short)
            }),
            ("static String toString(short)", SHOWN),
            ("static int toUnsignedInt(short)", |_, of| {
                Ok(Value::Int(int(of, 0)? & 0xffff))
            }),
            ("static long toUnsignedLong(short)", |_, of| {
                Ok(Value::Long(long(of, 0)? & 0xffff))
            }),
            ("static Short valueOf(short)", SAME),
            ("static Short valueOf(String,int)", |_, of| {
                narrow(of, Num::Short)
            }),
        ],
        constants: &[
            ("int BYTES", || Value::Int(2)),
            ("short MAX_VALUE", || Value::Short(i16::MAX)),
            ("short MIN_VALUE", || Value::Short(i16::MIN)),
            ("int SIZE", || Value::Int(16)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Integer",
        is: &["Number", "Comparable", "Object"],
        has: super::integers::INTEGER,
        constants: &[
            ("int BYTES", || Value::Int(4)),
            ("int MAX_VALUE", || Value::Int(i32::MAX)),
            ("int MIN_VALUE", || Value::Int(i32::MIN)),
            ("int SIZE", || Value::Int(32)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Long",
        is: &["Number", "Comparable", "Object"],
        has: super::integers::LONG,
        constants: &[
            ("int BYTES", || Value::Int(8)),
            ("long MAX_VALUE", || Value::Long(i64::MAX)),
            ("long MIN_VALUE", || Value::Long(i64::MIN)),
            ("int SIZE", || Value::Int(64)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Float",
        is: &["Number", "Comparable", "Object"],
        has: &[
            ("static int compare(float,float)", ordered),
            ("int compareTo(Float)", ordered),
            ("static int floatToIntBits(float)", |_, of| {
                Ok(Value::Int(bits(&of[0])?))
            }),
            ("static int floatToRawIntBits(float)", |_, of| {
                Ok(Value::Int(bits(&of[0])?))
            }),
            ("static int hashCode(float)", HASHED),
            ("static float intBitsToFloat(int)", |_, of| {
                Ok(Value::Float(f32::from_bits(int(of, 0)?.cast_unsigned())))
            }),
            ("static boolean isFinite(float)", |_, of| {
                Ok(is(double(of, 0)?.is_finite()))
            }),
            ("boolean isInfinite()", |_, of| {
                Ok(is(double(of, 0)?.is_infinite()))
            }),
            ("static boolean isInfinite(float)", |_, of| {
                Ok(is(double(of, 0)?.is_infinite()))
            }),
            ("boolean isNaN()", |_, of| Ok(is(double(of, 0)?.is_nan()))),
            ("static boolean isNaN(float)", |_, of| {
                Ok(is(double(of, 0)?.is_nan()))
            }),
            ("static float max(float,float)", most),
            ("static float min(float,float)", least),
            ("static float parseFloat(String)", |_, of| {
                let read = decimal::<f32>(&text(of, 0)?)?;
                Ok(Value::Float(read))
            }),
            ("static float sum(float,float)", |_, of| {
                Ok(Value::Float(float(&of[0])? + float(&of[1])?))
            }),
            ("static String toString(float)", |_, of| {
                Ok(Value::text(show_float(float(&of[0])?)))
            }),
            ("static Float valueOf(float)", SAME),
        ],
        constants: &[
            ("int BYTES", || Value::Int(4)),
            ("int MAX_EXPONENT", || Value::Int(127)),
            ("float MAX_VALUE", || Value::Float(f32::MAX)),
            ("int MIN_EXPONENT", || Value::Int(-126)),
            ("float MIN_NORMAL", || Value::Float(f32::MIN_POSITIVE)),
            ("float MIN_VALUE", || Value::Float(f32::from_bits(1))),
            ("float NaN", || Value::Float(f32::NAN)),
            ("float NEGATIVE_INFINITY", || {
                Value::Float(f32::NEG_INFINITY)
            }),
            ("float POSITIVE_INFINITY", || Value::Float(f32::INFINITY)),
            ("int SIZE", || Value::Int(32)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Double",
        is: &["Number", "Comparable", "Object"],
        has: &[
            ("static int compare(double,double)", ordered),
            ("int compareTo(Double)", ordered),
            ("static long doubleToLongBits(double)", |_, of| {
                let of = double(of, 0)?;
                let of = if of.is_nan() { f64::NAN } else { of };
                Ok(Value::Long(of.to_bits().cast_signed()))
            }),
            ("static long doubleToRawLongBits(double)", |_, of| {
                Ok(Value::Long(double(of, 0)?.to_bits().cast_signed()))
            }),
            ("static int hashCode(double)", HASHED),
            ("static boolean isFinite(double)", |_, of| {
                Ok(is(double(of, 0)?.is_finite()))
            }),
            ("boolean isInfinite()", |_, of| {
                Ok(is(double(of, 0)?.is_infinite()))
            }),
            ("static boolean isInfinite(double)", |_, of| {
                Ok(is(double(of, 0)?.is_infinite()))
            }),
            ("boolean isNaN()", |_, of| Ok(is(double(of, 0)?.is_nan()))),
            ("static boolean isNaN(double)", |_, of| {
                Ok(is(double(of, 0)?.is_nan()))
            }),
            ("static double longBitsToDouble(long)", |_, of| {
                Ok(Value::Double(f64::from_bits(long(of, 0)?.cast_unsigned())))
            }),
            ("static double max(double,double)", most),
            ("static double min(double,double)", least),
            ("static double parseDouble(String)", |_, of| {
                Ok(Value::Double(decimal(&text(of, 0)?)?))
            }),
            ("static double sum(double,double)", |_, of| {
                Ok(Value::Double(double(of, 0)? + double(of, 1)?))
            }),
            ("static String toString(double)", |_, of| {
                Ok(Value::text(show_double(double(of, 0)?)))
            }),
            ("static Double valueOf(double)", SAME),
        ],
        constants: &[
            ("int BYTES", || Value::Int(8)),
            ("int MAX_EXPONENT", || Value::Int(1023)),
            ("double MAX_VALUE", || Value::Double(f64::MAX)),
            ("int MIN_EXPONENT", || Value::Int(-1022)),
            ("double MIN_NORMAL", || Value::Double(f64::MIN_POSITIVE)),
            ("double MIN_VALUE", || Value::Double(f64::from_bits(1))),
            ("double NaN", || Value::Double(f64::NAN)),
            ("double NEGATIVE_INFINITY", || {
                Value::Double(f64::NEG_INFINITY)
            }),
            ("double POSITIVE_INFINITY", || Value::Double(f64::INFINITY)),
            ("int SIZE", || Value::Int(64)),
        ],
        ..Listed::PLAIN
    },
];

pub(super) const SAME: Native = |_, of| Ok(of[0].clone());

pub(super) const HASHED: Native = |_, of| Ok(Value::Int(hash(&of[0])));

pub(super) const SHOWN: Native = |_, of| Ok(Value::text(show(&of[0])));

pub(super) fn ordered(_: &mut Run<'_>, of: &[Value]) -> Done {
    Ok(Value::Int(whole(compare(&of[0], &of[1])?)))
}

/// The greater of two numbers, or the one that is none.
pub(super) fn most(_: &mut Run<'_>, of: &[Value]) -> Done {
    let is_second = compare(&of[0], &of[1])?.is_lt();
    Ok(of[usize::from(is_second)].clone())
}

/// The smaller of two numbers, or the one that is none.
pub(super) fn least(_: &mut Run<'_>, of: &[Value]) -> Done {
    if double(of, 0)?.is_nan() || double(of, 1)?.is_nan() {
        return Ok(Value::Double(f64::NAN).number_as(of[0].num().ok_or_else(null)?));
    }
    let is_second = compare(&of[0], &of[1])?.is_gt();
    Ok(of[usize::from(is_second)].clone())
}

fn float(of: &Value) -> Result<f32, Fault> {
    of.as_float().ok_or_else(null)
}

fn bits(of: &Value) -> Result<i32, Fault> {
    let of = float(of)?;
    let of = if of.is_nan() { f32::NAN } else { of };
    Ok(of.to_bits().cast_signed())
}

/// `of` in base `radix`, in small letters.
pub(super) fn digits(mut of: u64, radix: u32) -> String {
    let mut digits = Vec::new();
    loop {
        let digit = u32::try_from(of % u64::from(radix)).unwrap_or(0);
        digits.push(char::from_digit(digit, radix).unwrap_or('0'));
        of /= u64::from(radix);
        if of == 0 {
            return digits.into_iter().rev().collect();
        }
    }
}

/// The base that an argument names, 10 if there is none.
pub(super) fn radix(of: &[Value]) -> Result<u32, Fault> {
    let Some(radix) = of.get(1).and_then(Value::as_int) else {
        return Ok(10);
    };
    let known = u32::try_from(radix)
        .ok()
        .filter(|radix| (2..=36).contains(radix));
    known.ok_or_else(|| {
        let why = if radix < 2 {
            format!("radix {radix} less than Character.MIN_RADIX")
        } else {
            format!("radix {radix} greater than Character.MAX_RADIX")
        };
        thrown("NumberFormatException", why)
    })
}

pub(super) fn unread(text: &str, radix: u32) -> Fault {
    let under = if radix == 10 {
        String::new()
    } else {
        format!(" under radix {radix}")
    };
    thrown(
        "NumberFormatException",
        format!("For input string: \"{text}\"{under}"),
    )
}

/// The whole number of a text, which may begin with a sign.
pub(super) fn parsed(of: &[Value]) -> Result<i128, Fault> {
    if of[0].is_null() {
        return Err(thrown(
            "NumberFormatException",
            "Cannot parse null string: null",
        ));
    }
    let (text, radix) = (text(of, 0)?, radix(of)?);
    i128::from_str_radix(&text, radix).map_err(|_| unread(&text, radix))
}

/// A `byte` or `short` of a text.
fn narrow(of: &[Value], to: Num) -> Done {
    let read = parsed(of)?;
    let (radix, text) = (radix(of)?, text(of, 0)?);
    let read = i32::try_from(read).map_err(|_| unread(&text, radix))?;
    let narrow = Value::Int(read).number_as(to);
    if narrow.as_int() == Some(read) {
        return Ok(narrow);
    }
    let why = format!("Value out of range. Value:\"{text}\" Radix:{radix}");
    Err(thrown("NumberFormatException", why))
}

/// A number with a fraction, as Java reads it: with spaces around it, and a `d` or `f` after it.
pub(super) fn decimal<T: std::str::FromStr>(text: &str) -> Result<T, Fault> {
    let trimmed = super::text::trimmed(text);
    if trimmed.is_empty() {
        return Err(thrown("NumberFormatException", "empty String"));
    }
    let bare = trimmed.trim_start_matches(['+', '-']);
    let is_named = matches!(bare, "NaN" | "Infinity");
    let number = trimmed
        .strip_suffix(['d', 'D', 'f', 'F'])
        .unwrap_or(trimmed);
    let is_plain = number
        .bytes()
        .all(|byte| byte.is_ascii_digit() || b"+-.eE".contains(&byte));
    let read = if is_named { trimmed } else { number };
    let read = read.parse().ok().filter(|_| is_named || is_plain);
    read.ok_or_else(|| unread(trimmed, 10))
}

/// What Java throws for a division by nothing.
pub(super) fn by_zero() -> Fault {
    thrown("ArithmeticException", "/ by zero")
}
