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
    let illegal = |why: String| thrown("IllegalArgumentException", why);
    let bare = of.trim_end_matches('=');
    if bare.len() % 4 == 1 {
        let why = "Input byte[] should at least have 2 bytes for base64 bytes";
        return Err(illegal(why.to_owned()));
    }
    if of.len() != bare.len() && !of.len().is_multiple_of(4) {
        return Err(illegal(
            "Input byte array has wrong 4-byte ending unit".to_owned(),
        ));
    }
    let mut to = Vec::with_capacity(bare.len() / 4 * 3 + 2);
    let (mut bits, mut count) = (0_u32, 0);
    for byte in bare.bytes() {
        let plain = match byte {
            b'-' if is_url => b'+',
            b'_' if is_url => b'/',
            b'+' | b'/' if is_url => b' ',
            byte => byte,
        };
        let digit = LETTERS.iter().position(|letter| *letter == plain);
        let digit = digit.and_then(|digit| u32::try_from(digit).ok());
        let digit = digit.ok_or_else(|| illegal(format!("Illegal base64 character {byte:x}")))?;
        bits = bits << 6 | digit;
        count += 6;
        if count >= 8 {
            count -= 8;
            to.push(u8::try_from(bits >> count & 0xff).unwrap_or(0));
        }
    }
    Ok(to)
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
            ("String encodeToString(byte[])", |run, of| {
                let bytes = items(of, 1)?;
                let bytes = bytes.iter().filter_map(|byte| match byte {
                    Value::Byte(byte) => Some(byte.cast_unsigned()),
                    _ => None,
                });
                let does = does(of)?;
                let bytes: Vec<u8> = bytes.collect();
                super::strings::written(
                    run,
                    encode(&bytes, does & FOR_URLS != 0, does & UNPADDED == 0),
                )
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
