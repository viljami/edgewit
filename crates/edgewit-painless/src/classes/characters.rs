//! `Character` and `Boolean`.

use std::sync::LazyLock;

use fancy_regex::Regex;

use super::{
    Done, Listed,
    boxed::digits,
    given::{int, is, text, truth},
    text as letters,
};
use crate::{
    fault::{Fault, null},
    value::Value,
};

/// The letter that an argument stands for, which is a `char` or a code point.
fn letter(of: &[Value], at: usize) -> Result<char, Fault> {
    Ok(u32::try_from(int(of, at)?)
        .ok()
        .and_then(char::from_u32)
        .unwrap_or('\u{fffd}'))
}

/// The first half of a letter, which is all of most.
fn unit(of: char) -> Value {
    Value::Char(letters::units(&of.to_string())[0])
}

/// The only letter that `mapped` gives, or `of` itself.
fn only(of: char, mut mapped: impl Iterator<Item = char>) -> char {
    mapped
        .next()
        .filter(|_| mapped.next().is_none())
        .unwrap_or(of)
}

/// Unicode's kinds of letters that Rust does not tell apart.
static UNKNOWN: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Cn}").ok());
static DIGIT: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{Nd}").ok());
static LETTER: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\p{L}").ok());

fn is_of(letter: char, kind: Option<&Regex>) -> bool {
    let mut text = [0; 4];
    let text = letter.encode_utf8(&mut text);
    kind.is_some_and(|kind| kind.is_match(text).unwrap_or(false))
}

fn is_white(of: char) -> bool {
    matches!(of, '\t'..='\r' | '\u{1c}'..='\u{1f}')
        || of.is_whitespace() && !matches!(of, '\u{85}' | '\u{a0}' | '\u{2007}' | '\u{202f}')
}

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.lang.Character",
        is: &["Comparable", "Object"],
        has: &[
            ("char charValue()", |_, of| Ok(of[0].clone())),
            ("static int charCount(int)", |_, of| {
                Ok(Value::Int(if int(of, 0)? >= 0x10000 { 2 } else { 1 }))
            }),
            ("static int compare(char,char)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("int compareTo(Character)", |_, of| {
                Ok(Value::Int(int(of, 0)? - int(of, 1)?))
            }),
            ("static int digit(int,int)", |_, of| {
                let radix = u32::try_from(int(of, 1)?).unwrap_or(0);
                let is_known = (2..=36).contains(&radix);
                let digit = letter(of, 0)?.to_digit(if is_known { radix } else { 10 });
                Ok(Value::Int(
                    digit.filter(|_| is_known).map_or(-1, u32::cast_signed),
                ))
            }),
            ("static char forDigit(int,int)", |_, of| {
                let digit = digits(i64::from(int(of, 0)?).unsigned_abs(), 36);
                let known = (0..int(of, 1)?).contains(&int(of, 0)?);
                let unit = digit.bytes().next().filter(|_| known).unwrap_or(0);
                Ok(Value::Char(unit.into()))
            }),
            ("static int getNumericValue(int)", |_, of| {
                Ok(Value::Int(
                    letter(of, 0)?.to_digit(36).map_or(-1, u32::cast_signed),
                ))
            }),
            ("static int hashCode(char)", |_, of| {
                Ok(Value::Int(int(of, 0)?))
            }),
            ("static boolean isAlphabetic(int)", |_, of| {
                Ok(is(letter(of, 0)?.is_alphabetic()))
            }),
            ("static boolean isDefined(int)", |_, of| {
                Ok(is(!is_of(letter(of, 0)?, UNKNOWN.as_ref())))
            }),
            ("static boolean isDigit(int)", |_, of| {
                Ok(is(is_of(letter(of, 0)?, DIGIT.as_ref())))
            }),
            ("static boolean isISOControl(int)", |_, of| {
                Ok(is(letter(of, 0)?.is_control()))
            }),
            ("static boolean isLetter(int)", |_, of| {
                Ok(is(is_of(letter(of, 0)?, LETTER.as_ref())))
            }),
            ("static boolean isLetterOrDigit(int)", |_, of| {
                let letter = letter(of, 0)?;
                Ok(is(
                    is_of(letter, LETTER.as_ref()) || is_of(letter, DIGIT.as_ref())
                ))
            }),
            ("static boolean isLowerCase(int)", |_, of| {
                Ok(is(letter(of, 0)?.is_lowercase()))
            }),
            ("static boolean isUpperCase(int)", |_, of| {
                Ok(is(letter(of, 0)?.is_uppercase()))
            }),
            ("static boolean isSpaceChar(int)", |_, of| {
                let letter = letter(of, 0)?;
                Ok(is(letter.is_whitespace() && !letter.is_control()))
            }),
            ("static boolean isWhitespace(int)", |_, of| {
                Ok(is(is_white(letter(of, 0)?)))
            }),
            ("static char toLowerCase(char)", |_, of| {
                let letter = letter(of, 0)?;
                Ok(unit(only(letter, letter.to_lowercase())))
            }),
            ("static char toUpperCase(char)", |_, of| {
                let letter = letter(of, 0)?;
                Ok(unit(only(letter, letter.to_uppercase())))
            }),
            ("static char[] toChars(int)", |_, of| {
                let letter = letter(of, 0)?;
                let units = letters::units(&letter.to_string())
                    .into_iter()
                    .map(Value::Char);
                Ok(Value::array(
                    crate::types::Type::Num(crate::types::Num::Char),
                    units.collect(),
                ))
            }),
            ("static String toString(char)", |_, of| {
                Ok(Value::text(letter(of, 0)?.to_string()))
            }),
            ("static Character valueOf(char)", |_, of| Ok(of[0].clone())),
        ],
        constants: &[
            ("int BYTES", || Value::Int(2)),
            ("char MAX_VALUE", || Value::Char(u16::MAX)),
            ("char MIN_VALUE", || Value::Char(0)),
            ("int MIN_RADIX", || Value::Int(2)),
            ("int MAX_RADIX", || Value::Int(36)),
            ("int SIZE", || Value::Int(16)),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.lang.Boolean",
        is: &["Comparable", "Object"],
        has: &[
            ("boolean booleanValue()", |_, of| Ok(of[0].clone())),
            ("static int compare(boolean,boolean)", ordered),
            ("int compareTo(Boolean)", ordered),
            ("static int hashCode(boolean)", |_, of| {
                Ok(Value::Int(crate::value::hash(&of[0])))
            }),
            ("static boolean logicalAnd(boolean,boolean)", |_, of| {
                Ok(is(truth(of, 0)? && truth(of, 1)?))
            }),
            ("static boolean logicalOr(boolean,boolean)", |_, of| {
                Ok(is(truth(of, 0)? || truth(of, 1)?))
            }),
            ("static boolean logicalXor(boolean,boolean)", |_, of| {
                Ok(is(truth(of, 0)? != truth(of, 1)?))
            }),
            ("static boolean parseBoolean(String)", |_, of| {
                Ok(is(
                    !of[0].is_null() && text(of, 0)?.eq_ignore_ascii_case("true")
                ))
            }),
            ("static String toString(boolean)", |_, of| {
                Ok(Value::text(truth(of, 0)?.to_string()))
            }),
            ("static Boolean valueOf(boolean)", |_, of| Ok(of[0].clone())),
        ],
        constants: &[
            ("Boolean TRUE", || Value::Bool(true)),
            ("Boolean FALSE", || Value::Bool(false)),
        ],
        ..Listed::PLAIN
    },
];

fn ordered(_: &mut crate::run::Run<'_>, of: &[Value]) -> Done {
    let (Some(Value::Bool(one)), Some(Value::Bool(two))) = (of.first(), of.get(1)) else {
        return Err(null());
    };
    Ok(Value::Int(i32::from(*one) - i32::from(*two)))
}
