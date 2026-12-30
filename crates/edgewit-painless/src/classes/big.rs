//! `BigInteger`: whole numbers of any size.

use num_bigint::{BigInt, Sign};
use num_integer::Integer;
use num_traits::{One, Signed, ToPrimitive, Zero};

use super::{
    Done, Listed, Native,
    given::{int, is, long, object, text},
};
use crate::{
    fault::{Fault, null, thrown},
    run::Run,
    types::{Num, Type},
    value::{Object, Value},
};

/// How many bits a number may have: calculating with longer ones takes too long.
const MOST_BITS: u64 = 1 << 20;

pub(super) const CLASSES: &[Listed] = &[Listed {
    name: "java.math.BigInteger",
    is: &["Number", "Comparable"],
    makes: &[
        ("(String)", |_, of| read(&text(of, 0)?, 10)),
        ("(String,int)", |_, of| read(&text(of, 0)?, int(of, 1)?)),
    ],
    has: MEMBERS,
    constants: &[
        ("BigInteger ONE", || kept(BigInt::one())),
        ("BigInteger TEN", || kept(BigInt::from(10))),
        ("BigInteger ZERO", || kept(BigInt::zero())),
    ],
    ..Listed::PLAIN
}];

fn kept(of: BigInt) -> Value {
    Value::object(Object::Big(of))
}

fn big(of: &[Value], at: usize) -> Result<&BigInt, Fault> {
    match object(of, at)? {
        Object::Big(of) => Ok(of),
        _ => Err(null()),
    }
}

/// A number of at most [`MOST_BITS`], whose bytes count for the script.
fn made(run: &mut Run<'_>, of: BigInt) -> Done {
    within(of.bits())?;
    run.grow(usize::try_from(of.bits() / 8).unwrap_or(usize::MAX))?;
    Ok(kept(of))
}

fn within(bits: u64) -> Result<(), Fault> {
    if bits > MOST_BITS {
        let why = "BigInteger would overflow supported range";
        return Err(thrown("ArithmeticException", why));
    }
    Ok(())
}

fn arithmetic(why: &str) -> Fault {
    thrown("ArithmeticException", why)
}

fn divisor(of: &[Value]) -> Result<&BigInt, Fault> {
    let by = big(of, 1)?;
    if by.is_zero() {
        return Err(arithmetic("BigInteger divide by zero"));
    }
    Ok(by)
}

/// The number that a remainder is taken of, which has to be more than 0.
fn modulus(of: &[Value], at: usize) -> Result<&BigInt, Fault> {
    let by = big(of, at)?;
    if by.is_positive() {
        return Ok(by);
    }
    Err(arithmetic("BigInteger: modulus not positive"))
}

fn read(text: &str, radix: i32) -> Done {
    let refuse = |why: &str| thrown("NumberFormatException", why);
    let base = u32::try_from(radix)
        .ok()
        .filter(|base| (2..=36).contains(base));
    let base = base.ok_or_else(|| refuse("Radix out of range"))?;
    if text.is_empty() {
        return Err(refuse("Zero length BigInteger"));
    }
    let digits = text.strip_prefix(['-', '+']).unwrap_or(text);
    if digits.is_empty() {
        return Err(refuse("Zero length BigInteger"));
    }
    if digits.contains(['-', '+']) {
        return Err(refuse("Illegal embedded sign character"));
    }
    within(
        u64::try_from(digits.len())
            .unwrap_or(u64::MAX)
            .saturating_mul(3),
    )?;
    let is_read = digits.chars().all(|digit| digit.is_digit(base));
    let number = BigInt::parse_bytes(digits.as_bytes(), base).filter(|_| is_read);
    let number = number.ok_or_else(|| {
        let why = format!("For input string: \"{digits}\"");
        thrown("NumberFormatException", why)
    })?;
    Ok(kept(if text.starts_with('-') {
        -number
    } else {
        number
    }))
}

/// A place of a bit.
fn bit(of: &[Value]) -> Result<u64, Fault> {
    let at = u64::try_from(int(of, 1)?).map_err(|_| arithmetic("Negative bit address"))?;
    within(at)?;
    Ok(at)
}

/// `of` with its bits moved to the left, or to the right if `by` is less than 0.
fn moved(run: &mut Run<'_>, of: &BigInt, by: i64) -> Done {
    let places = by.unsigned_abs();
    if by < 0 {
        return made(run, of >> places);
    }
    if of.is_zero() {
        return Ok(kept(BigInt::zero()));
    }
    within(of.bits().saturating_add(places))?;
    made(run, of << places)
}

/// How many bits differ from the sign.
fn counted(of: &BigInt) -> u64 {
    if of.is_negative() {
        (-of - 1_i32).magnitude().count_ones()
    } else {
        of.magnitude().count_ones()
    }
}

/// How many bits it takes without a sign.
fn length(of: &BigInt) -> u64 {
    if of.is_negative() {
        (-of - 1_i32).bits()
    } else {
        of.bits()
    }
}

fn bits(of: u64) -> Value {
    Value::Int(i32::try_from(of).unwrap_or(i32::MAX))
}

/// The number if it is one that `to` holds.
fn exact<T>(of: &[Value], name: &str, to: impl Fn(&BigInt) -> Option<T>) -> Result<T, Fault> {
    to(big(of, 0)?).ok_or_else(|| arithmetic(&format!("BigInteger out of {name} range")))
}

const MEMBERS: &[(&str, Native)] = &[
    ("BigInteger abs()", |_, of| Ok(kept(big(of, 0)?.abs()))),
    ("BigInteger add(BigInteger)", |run, of| {
        let sum = big(of, 0)? + big(of, 1)?;
        made(run, sum)
    }),
    ("BigInteger and(BigInteger)", |run, of| {
        let both = big(of, 0)? & big(of, 1)?;
        made(run, both)
    }),
    ("BigInteger andNot(BigInteger)", |run, of| {
        let rest = big(of, 0)? & !big(of, 1)?;
        made(run, rest)
    }),
    ("int bitCount()", |_, of| Ok(bits(counted(big(of, 0)?)))),
    ("int bitLength()", |_, of| Ok(bits(length(big(of, 0)?)))),
    ("byte byteValueExact()", |_, of| {
        exact(of, "byte", ToPrimitive::to_i8).map(Value::Byte)
    }),
    ("BigInteger clearBit(int)", |run, of| {
        let mut number = big(of, 0)?.clone();
        number.set_bit(bit(of)?, false);
        made(run, number)
    }),
    ("BigInteger divide(BigInteger)", |run, of| {
        let part = big(of, 0)? / divisor(of)?;
        made(run, part)
    }),
    ("BigInteger[] divideAndRemainder(BigInteger)", |run, of| {
        let (part, rest) = big(of, 0)?.div_rem(divisor(of)?);
        let both = vec![made(run, part)?, made(run, rest)?];
        Ok(Value::array(Type::class("BigInteger"), both))
    }),
    ("BigInteger flipBit(int)", |run, of| {
        let (mut number, at) = (big(of, 0)?.clone(), bit(of)?);
        number.set_bit(at, !number.bit(at));
        made(run, number)
    }),
    ("BigInteger gcd(BigInteger)", |run, of| {
        let shared = big(of, 0)?.gcd(big(of, 1)?);
        made(run, shared)
    }),
    ("int getLowestSetBit()", |_, of| {
        let lowest = big(of, 0)?.trailing_zeros();
        Ok(lowest.map_or(Value::Int(-1), bits))
    }),
    ("int intValueExact()", |_, of| {
        exact(of, "int", ToPrimitive::to_i32).map(Value::Int)
    }),
    ("long longValueExact()", |_, of| {
        exact(of, "long", ToPrimitive::to_i64).map(Value::Long)
    }),
    ("BigInteger max(BigInteger)", |_, of| {
        let (one, two) = (big(of, 0)?, big(of, 1)?);
        Ok(kept(if one >= two { one } else { two }.clone()))
    }),
    ("BigInteger min(BigInteger)", |_, of| {
        let (one, two) = (big(of, 0)?, big(of, 1)?);
        Ok(kept(if one <= two { one } else { two }.clone()))
    }),
    ("BigInteger mod(BigInteger)", |run, of| {
        let rest = big(of, 0)?.mod_floor(modulus(of, 1)?);
        made(run, rest)
    }),
    ("BigInteger modInverse(BigInteger)", |run, of| {
        let inverse = big(of, 0)?.modinv(modulus(of, 1)?);
        made(
            run,
            inverse.ok_or_else(|| arithmetic("BigInteger not invertible."))?,
        )
    }),
    ("BigInteger modPow(BigInteger,BigInteger)", |run, of| {
        let (base, power, by) = (big(of, 0)?, big(of, 1)?, modulus(of, 2)?);
        // Each bit of the power multiplies once.
        let steps = power.bits().saturating_mul(by.bits() / 64 + 1);
        let steps = steps.saturating_mul(by.bits() / 64 + 1);
        if steps > 1 << 28 {
            return Err(arithmetic("BigInteger would overflow supported range"));
        }
        if power.is_negative() {
            let inverse = base.modinv(by);
            let inverse = inverse.ok_or_else(|| arithmetic("BigInteger not invertible."))?;
            return made(run, inverse.modpow(&-power, by));
        }
        made(run, base.modpow(power, by).mod_floor(by))
    }),
    ("BigInteger multiply(BigInteger)", |run, of| {
        let (one, two) = (big(of, 0)?, big(of, 1)?);
        within(one.bits().saturating_add(two.bits()))?;
        made(run, one * two)
    }),
    ("BigInteger negate()", |_, of| {
        let number = big(of, 0)?;
        Ok(kept(-number))
    }),
    ("BigInteger not()", |_, of| {
        let number = big(of, 0)?;
        Ok(kept(!number))
    }),
    ("BigInteger or(BigInteger)", |run, of| {
        let either = big(of, 0)? | big(of, 1)?;
        made(run, either)
    }),
    ("BigInteger pow(int)", |run, of| {
        let (base, power) = (big(of, 0)?, int(of, 1)?);
        let power = u32::try_from(power).map_err(|_| arithmetic("Negative exponent"))?;
        if base.bits() > 1 {
            within(base.bits().saturating_mul(u64::from(power)))?;
        }
        made(run, base.pow(power))
    }),
    ("BigInteger remainder(BigInteger)", |run, of| {
        let rest = big(of, 0)? % divisor(of)?;
        made(run, rest)
    }),
    ("BigInteger setBit(int)", |run, of| {
        let mut number = big(of, 0)?.clone();
        number.set_bit(bit(of)?, true);
        made(run, number)
    }),
    ("BigInteger shiftLeft(int)", |run, of| {
        moved(run, big(of, 0)?, i64::from(int(of, 1)?))
    }),
    ("BigInteger shiftRight(int)", |run, of| {
        moved(run, big(of, 0)?, -i64::from(int(of, 1)?))
    }),
    ("short shortValueExact()", |_, of| {
        exact(of, "short", ToPrimitive::to_i16).map(Value::Short)
    }),
    ("int signum()", |_, of| {
        Ok(Value::Int(match big(of, 0)?.sign() {
            Sign::Minus => -1,
            Sign::NoSign => 0,
            Sign::Plus => 1,
        }))
    }),
    ("BigInteger subtract(BigInteger)", |run, of| {
        let rest = big(of, 0)? - big(of, 1)?;
        made(run, rest)
    }),
    ("boolean testBit(int)", |_, of| {
        let at = u64::try_from(int(of, 1)?).map_err(|_| arithmetic("Negative bit address"))?;
        Ok(is(big(of, 0)?.bit(at)))
    }),
    ("byte[] toByteArray()", |_, of| {
        let bytes = big(of, 0)?.to_signed_bytes_be();
        let bytes = bytes.iter().map(|byte| Value::Byte(byte.cast_signed()));
        Ok(Value::array(Type::Num(Num::Byte), bytes.collect()))
    }),
    ("String toString(int)", |_, of| {
        let base = u32::try_from(int(of, 1)?).ok();
        let base = base.filter(|base| (2..=36).contains(base)).unwrap_or(10);
        Ok(Value::text(big(of, 0)?.to_str_radix(base)))
    }),
    ("static BigInteger valueOf(long)", |_, of| {
        Ok(kept(BigInt::from(long(of, 0)?)))
    }),
    ("BigInteger xor(BigInteger)", |run, of| {
        let other = big(of, 0)? ^ big(of, 1)?;
        made(run, other)
    }),
];
