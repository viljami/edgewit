//! `Base64`, and Painless's `encodeBase64` and `decodeBase64` of texts.

use std::cell::Cell;

use super::{
    Done, Listed, Native,
    given::{items, object, text},
};
use crate::{
    fault::{Fault, null, thrown},
    types::{Num, Type},
    value::{Object, Value},
};

const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
/// What an encoder or decoder does differently.
const FOR_URLS: i32 = 1;
const UNPADDED: i32 = 2;

pub(super) fn encode(of: &[u8], is_url: bool, is_padded: bool) -> String {
    let mut to = String::with_capacity(of.len().div_ceil(3) * 4);
    for part in of.chunks(3) {
        let byte = |at: usize| u32::from(part.get(at).copied().unwrap_or(0));
        let bits = byte(0) << 16 | byte(1) << 8 | byte(2);
        for at in 0..4 {
            if at > part.len() {
                if is_padded {
                    to.push('=');
                }
                continue;
            }
            let place = usize::try_from(bits >> (18 - 6 * at) & 63).unwrap_or(0);
            to.push(match (LETTERS[place], is_url) {
                (b'+', true) => '-',
                (b'/', true) => '_',
                (letter, _) => char::from(letter),
            });
        }
    }
    to
}

pub(super) fn decode(of: &str, is_url: bool) -> Result<Vec<u8>, Fault> {
    decoded(of, is_url).map_err(|why| thrown("IllegalArgumentException", why))
}

/// The bytes that `of` is in Base64, as `java.util.Base64` decodes it.
///
/// # Errors
///
/// What Java says of a text that is none.
pub fn decoded(of: &str, is_url: bool) -> Result<Vec<u8>, String> {
    // Java reads the text as Latin-1.
    let of: Vec<u8> = of
        .chars()
        .map(|letter| u8::try_from(letter).unwrap_or(b'?'))
        .collect();
    if of.len() == 1 {
        return Err("Input byte[] should at least have 2 bytes for base64 bytes".to_owned());
    }
    let mut to = Vec::with_capacity(of.len() / 4 * 3 + 2);
    let (mut bits, mut count, mut at) = (0_u32, 0, 0);
    while let Some(&byte) = of.get(at) {
        at += 1;
        if byte == b'=' {
            let is_second_there = of.get(at) == Some(&b'=');
            if count == 2 {
                at += 1;
            }
            if count == 0 || count == 2 && !is_second_there {
                return Err("Input byte array has wrong 4-byte ending unit".to_owned());
            }
            break;
        }
        let digit = digit(byte, is_url).ok_or_else(|| {
            let shown = i32::from(i8::from_ne_bytes([byte]));
            let sign = if shown < 0 { "-" } else { "" };
            format!("Illegal base64 character {sign}{:x}", shown.unsigned_abs())
        })?;
        bits = bits << 6 | digit;
        count += 1;
        if count == 4 {
            to.extend(&bits.to_be_bytes()[1..]);
            (bits, count) = (0, 0);
        }
    }
    match count {
        1 => return Err("Last unit does not have enough valid bits".to_owned()),
        2 => to.extend(&(bits << 12).to_be_bytes()[1..2]),
        3 => to.extend(&(bits << 6).to_be_bytes()[1..3]),
        _ => {}
    }
    if at < of.len() {
        return Err(format!(
            "Input byte array has incorrect ending byte at {at}"
        ));
    }
    Ok(to)
}

/// The six bits that the letter `byte` stands for.
fn digit(byte: u8, is_url: bool) -> Option<u32> {
    let plain = match byte {
        b'-' if is_url => b'+',
        b'_' if is_url => b'/',
        b'+' | b'/' if is_url => return None,
        byte => byte,
    };
    let digit = LETTERS.iter().position(|letter| *letter == plain);
    digit.and_then(|digit| u32::try_from(digit).ok())
}

pub(super) fn decoded_text(of: &str) -> Done {
    Ok(Value::text(String::from_utf8_lossy(&decode(of, false)?)))
}

fn coder(class: &str, does: i32) -> Done {
    let class = super::named(class).ok_or_else(null)?;
    Ok(Value::object(Object::Plain(class, Cell::new(does))))
}

/// What the coder that a method is called on does differently.
fn does(of: &[Value]) -> Result<i32, Fault> {
    match object(of, 0)? {
        Object::Plain(_, does) => Ok(does.get()),
        _ => Err(null()),
    }
}

const CODERS: &[(&str, Native)] = &[
    ("static Base64.Decoder getDecoder()", |_, _| {
        coder("Base64.Decoder", 0)
    }),
    ("static Base64.Encoder getEncoder()", |_, _| {
        coder("Base64.Encoder", 0)
    }),
    ("static Base64.Decoder getUrlDecoder()", |_, _| {
        coder("Base64.Decoder", FOR_URLS)
    }),
    ("static Base64.Encoder getUrlEncoder()", |_, _| {
        coder("Base64.Encoder", FOR_URLS)
    }),
];

pub(super) static CLASSES: &[Listed] = &[
    Listed {
        name: "java.util.Base64",
        has: CODERS,
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Base64.Encoder",
        has: &[
            ("String encodeToString(byte[])", |_, of| {
                let bytes = items(of, 1)?;
                let bytes = bytes.iter().filter_map(|byte| match byte {
                    Value::Byte(byte) => Some(byte.cast_unsigned()),
                    _ => None,
                });
                let does = does(of)?;
                let bytes: Vec<u8> = bytes.collect();
                let text = encode(&bytes, does & FOR_URLS != 0, does & UNPADDED == 0);
                Ok(Value::text(text))
            }),
            ("Base64.Encoder withoutPadding()", |_, of| {
                coder("Base64.Encoder", does(of)? | UNPADDED)
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.util.Base64.Decoder",
        has: &[("byte[] decode(String)", |run, of| {
            let bytes = decode(&text(of, 1)?, does(of)? & FOR_URLS != 0)?;
            run.grow(bytes.len() * size_of::<Value>())?;
            let bytes = bytes
                .into_iter()
                .map(|byte| Value::Byte(byte.cast_signed()));
            Ok(Value::array(Type::Num(Num::Byte), bytes.collect()))
        })],
        ..Listed::PLAIN
    },
];
