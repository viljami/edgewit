//! What `Integer` and `Long` do.

use super::{
    Done, Native,
    boxed::{HASHED, SAME, SHOWN, by_zero, digits, least, most, ordered, parsed, radix, unread},
    given::{int, long, text},
};
use crate::{
    fault::{Fault, thrown},
    value::{Value, show},
};

/// An `int` without its sign.
fn bare(of: &[Value], at: usize) -> Result<u32, Fault> {
    Ok(int(of, at)?.cast_unsigned())
}

/// A `long` without its sign.
fn wide(of: &[Value], at: usize) -> Result<u64, Fault> {
    Ok(long(of, at)?.cast_unsigned())
}

fn signed(of: u32) -> Value {
    Value::Int(of.cast_signed())
}

fn signed_long(of: u64) -> Value {
    Value::Long(of.cast_signed())
}

fn written(of: u64, radix: u32) -> Value {
    Value::text(digits(of, radix))
}

/// `of` with its sign, in the base that the second argument names.
fn in_radix(of: &[Value]) -> Done {
    let number = long(of, 0)?;
    let radix = radix(of).unwrap_or(10);
    let sign = if number < 0 { "-" } else { "" };
    Ok(Value::text(format!(
        "{sign}{}",
        digits(number.unsigned_abs(), radix)
    )))
}

fn parsed_int(of: &[Value]) -> Done {
    let read = i32::try_from(parsed(of)?);
    read.map(Value::Int).map_err(|_| again(of))
}

fn parsed_long(of: &[Value]) -> Done {
    let read = i64::try_from(parsed(of)?);
    read.map(Value::Long).map_err(|_| again(of))
}

/// A number that does not fit.
fn again(of: &[Value]) -> Fault {
    match (text(of, 0), radix(of)) {
        (Ok(text), Ok(radix)) => unread(&text, radix),
        (Err(fault), _) | (_, Err(fault)) => fault,
    }
}

/// `0x1f`, `#1f`, `017` or `17`, with a sign before it.
fn decoded(of: &[Value]) -> Result<i64, Fault> {
    let whole = text(of, 0)?;
    if whole.is_empty() {
        return Err(crate::fault::thrown(
            "NumberFormatException",
            "Zero length string",
        ));
    }
    let bare = whole.trim_start_matches(['-', '+']);
    let sign = if whole.starts_with('-') { "-" } else { "" };
    let hex = ["0x", "0X", "#"]
        .iter()
        .find_map(|start| bare.strip_prefix(start));
    let (digits, radix) = match (hex, bare.strip_prefix('0')) {
        (Some(hex), _) => (hex, 16),
        (None, Some(octal)) if !octal.is_empty() => (octal, 8),
        _ => (bare, 10),
    };
    let text = format!("{sign}{digits}");
    i64::from_str_radix(&text, radix).map_err(|_| unread(&text, radix))
}

pub(super) const INTEGER: &[(&str, Native)] = &[
    ("static int bitCount(int)", |_, of| {
        Ok(signed(bare(of, 0)?.count_ones()))
    }),
    ("static int compare(int,int)", ordered),
    ("int compareTo(Integer)", ordered),
    ("static int compareUnsigned(int,int)", |_, of| {
        Ok(Value::Int(super::math::whole(
            bare(of, 0)?.cmp(&bare(of, 1)?),
        )))
    }),
    ("static Integer decode(String)", |_, of| {
        let read = i32::try_from(decoded(of)?);
        read.map(Value::Int).map_err(|_| again(of))
    }),
    ("static int divideUnsigned(int,int)", |_, of| {
        Ok(signed(
            bare(of, 0)?.checked_div(bare(of, 1)?).ok_or_else(by_zero)?,
        ))
    }),
    ("static int hashCode(int)", HASHED),
    ("static int highestOneBit(int)", |_, of| {
        Ok(signed(
            1_u32
                .checked_shl(31_u32.wrapping_sub(bare(of, 0)?.leading_zeros()))
                .unwrap_or(0),
        ))
    }),
    ("static int lowestOneBit(int)", |_, of| {
        Ok(Value::Int(int(of, 0)? & int(of, 0)?.wrapping_neg()))
    }),
    ("static int max(int,int)", most),
    ("static int min(int,int)", least),
    ("static int numberOfLeadingZeros(int)", |_, of| {
        Ok(signed(bare(of, 0)?.leading_zeros()))
    }),
    ("static int numberOfTrailingZeros(int)", |_, of| {
        Ok(signed(bare(of, 0)?.trailing_zeros()))
    }),
    ("static int parseInt(String)", |_, of| parsed_int(of)),
    ("static int parseInt(String,int)", |_, of| parsed_int(of)),
    ("static int parseUnsignedInt(String)", |_, of| {
        parsed_bare(of)
    }),
    ("static int parseUnsignedInt(String,int)", |_, of| {
        parsed_bare(of)
    }),
    ("static int remainderUnsigned(int,int)", |_, of| {
        Ok(signed(
            bare(of, 0)?.checked_rem(bare(of, 1)?).ok_or_else(by_zero)?,
        ))
    }),
    ("static int reverse(int)", |_, of| {
        Ok(signed(bare(of, 0)?.reverse_bits()))
    }),
    ("static int reverseBytes(int)", |_, of| {
        Ok(signed(bare(of, 0)?.swap_bytes()))
    }),
    ("static int rotateLeft(int,int)", |_, of| {
        Ok(signed(bare(of, 0)?.rotate_left(bare(of, 1)? & 31)))
    }),
    ("static int rotateRight(int,int)", |_, of| {
        Ok(signed(bare(of, 0)?.rotate_right(bare(of, 1)? & 31)))
    }),
    ("static int signum(int)", |_, of| {
        Ok(Value::Int(int(of, 0)?.signum()))
    }),
    ("static String toBinaryString(int)", |_, of| {
        Ok(written(bare(of, 0)?.into(), 2))
    }),
    ("static String toHexString(int)", |_, of| {
        Ok(written(bare(of, 0)?.into(), 16))
    }),
    ("static String toOctalString(int)", |_, of| {
        Ok(written(bare(of, 0)?.into(), 8))
    }),
    ("static String toString(int)", SHOWN),
    ("static String toString(int,int)", |_, of| in_radix(of)),
    ("static long toUnsignedLong(int)", |_, of| {
        Ok(Value::Long(bare(of, 0)?.into()))
    }),
    ("static String toUnsignedString(int)", |_, of| {
        Ok(written(bare(of, 0)?.into(), 10))
    }),
    ("static String toUnsignedString(int,int)", |_, of| {
        Ok(written(bare(of, 0)?.into(), radix(of).unwrap_or(10)))
    }),
    ("static Integer valueOf(int)", SAME),
    ("static Integer valueOf(String,int)", |_, of| parsed_int(of)),
];

pub(super) const LONG: &[(&str, Native)] = &[
    ("static int bitCount(long)", |_, of| {
        Ok(signed(wide(of, 0)?.count_ones()))
    }),
    ("static int compare(long,long)", ordered),
    ("int compareTo(Long)", ordered),
    ("static int compareUnsigned(long,long)", |_, of| {
        Ok(Value::Int(super::math::whole(
            wide(of, 0)?.cmp(&wide(of, 1)?),
        )))
    }),
    ("static Long decode(String)", |_, of| {
        Ok(Value::Long(decoded(of)?))
    }),
    ("static long divideUnsigned(long,long)", |_, of| {
        Ok(signed_long(
            wide(of, 0)?.checked_div(wide(of, 1)?).ok_or_else(by_zero)?,
        ))
    }),
    ("static int hashCode(long)", HASHED),
    ("static long highestOneBit(long)", |_, of| {
        let shift = 63_u32.wrapping_sub(wide(of, 0)?.leading_zeros());
        Ok(signed_long(1_u64.checked_shl(shift).unwrap_or(0)))
    }),
    ("static long lowestOneBit(long)", |_, of| {
        Ok(Value::Long(long(of, 0)? & long(of, 0)?.wrapping_neg()))
    }),
    ("static long max(long,long)", most),
    ("static long min(long,long)", least),
    ("static int numberOfLeadingZeros(long)", |_, of| {
        Ok(signed(wide(of, 0)?.leading_zeros()))
    }),
    ("static int numberOfTrailingZeros(long)", |_, of| {
        Ok(signed(wide(of, 0)?.trailing_zeros()))
    }),
    ("static long parseLong(String)", |_, of| parsed_long(of)),
    ("static long parseLong(String,int)", |_, of| parsed_long(of)),
    ("static long parseUnsignedLong(String)", |_, of| {
        parsed_wide(of)
    }),
    ("static long parseUnsignedLong(String,int)", |_, of| {
        parsed_wide(of)
    }),
    ("static long remainderUnsigned(long,long)", |_, of| {
        Ok(signed_long(
            wide(of, 0)?.checked_rem(wide(of, 1)?).ok_or_else(by_zero)?,
        ))
    }),
    ("static long reverse(long)", |_, of| {
        Ok(signed_long(wide(of, 0)?.reverse_bits()))
    }),
    ("static long reverseBytes(long)", |_, of| {
        Ok(signed_long(wide(of, 0)?.swap_bytes()))
    }),
    ("static long rotateLeft(long,int)", |_, of| {
        Ok(signed_long(wide(of, 0)?.rotate_left(bare(of, 1)? & 63)))
    }),
    ("static long rotateRight(long,int)", |_, of| {
        Ok(signed_long(wide(of, 0)?.rotate_right(bare(of, 1)? & 63)))
    }),
    ("static int signum(long)", |_, of| {
        Ok(Value::Long(long(of, 0)?.signum()).number_as(crate::types::Num::Int))
    }),
    ("static long sum(long,long)", |_, of| {
        Ok(Value::Long(long(of, 0)?.wrapping_add(long(of, 1)?)))
    }),
    ("static String toBinaryString(long)", |_, of| {
        Ok(written(wide(of, 0)?, 2))
    }),
    ("static String toHexString(long)", |_, of| {
        Ok(written(wide(of, 0)?, 16))
    }),
    ("static String toOctalString(long)", |_, of| {
        Ok(written(wide(of, 0)?, 8))
    }),
    ("static String toString(long)", SHOWN),
    ("static String toString(long,int)", |_, of| in_radix(of)),
    ("static String toUnsignedString(long)", |_, of| {
        Ok(written(wide(of, 0)?, 10))
    }),
    ("static String toUnsignedString(long,int)", |_, of| {
        Ok(written(wide(of, 0)?, radix(of).unwrap_or(10)))
    }),
    ("static Long valueOf(long)", SAME),
    ("static Long valueOf(String,int)", |_, of| parsed_long(of)),
];

fn parsed_bare(of: &[Value]) -> Done {
    Ok(signed(
        u32::try_from(positive(of)?).map_err(|_| too_large(of, "int"))?,
    ))
}

fn parsed_wide(of: &[Value]) -> Done {
    Ok(signed_long(
        u64::try_from(positive(of)?).map_err(|_| too_large(of, "long"))?,
    ))
}

/// A number that has no sign before it.
fn positive(of: &[Value]) -> Result<i128, Fault> {
    let text = text(of, 0)?;
    if text.starts_with('-') && text.len() > 1 {
        let why = format!("Illegal leading minus sign on unsigned string {text}.");
        return Err(thrown("NumberFormatException", why));
    }
    parsed(of)
}

fn too_large(of: &[Value], to: &str) -> Fault {
    let text = show(&of[0]);
    let why = format!("String value {text} exceeds range of unsigned {to}.");
    thrown("NumberFormatException", why)
}
