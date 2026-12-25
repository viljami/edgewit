//! Base64 as Java's Jackson reads it from a JSON text: whitespace may stand between the groups of four characters, a
//! padded group may be followed by others, and the closing quote counts as a character of an unfinished group.

/// The bytes that `text` holds.
///
/// # Errors
///
/// What Jackson says about the first character that does not fit.
pub fn decode(text: &str) -> Result<Vec<u8>, String> {
    let mut rest = text.as_bytes();
    let mut out = Vec::new();
    loop {
        let blank = rest.iter().take_while(|byte| **byte <= b' ').count();
        rest = &rest[blank..];
        if rest.is_empty() {
            return Ok(out);
        }
        let bytes = group(&|at| rest.get(at).copied().unwrap_or(b'"'))?;
        out.extend(bytes);
        rest = rest.get(4..).unwrap_or_default();
    }
}

/// The one to three bytes of the group of the characters `at` 0 to 3.
fn group(at: &impl Fn(usize) -> u8) -> Result<Vec<u8>, String> {
    let mut bits = 0;
    for place in 0..4 {
        let byte = at(place);
        let Some(six) = six_bits(byte) else {
            if place >= 2 && byte == b'"' {
                return Err(UNFINISHED.to_owned());
            }
            if place >= 2 && byte == b'=' {
                if place == 2 && at(3) != b'=' {
                    return Err(refused(at(3), 3));
                }
                let [_, first, second, _] = u32::to_be_bytes(bits << (24 - 6 * place));
                return Ok([first, second][..place - 1].to_vec());
            }
            return Err(refused(byte, place));
        };
        bits = bits * 64 + u32::from(six);
    }
    Ok(bits.to_be_bytes()[1..].to_vec())
}

const UNFINISHED: &str = "Unexpected end of base64-encoded String: base64 variant 'MIME-NO-LINEFEEDS' expects padding (one \
                          or more '=' characters) at the end. This Base64Variant might have been incorrectly configured";

fn six_bits(byte: u8) -> Option<u8> {
    match byte {
        b'A'..=b'Z' => Some(byte - b'A'),
        b'a'..=b'z' => Some(byte - b'a' + 26),
        b'0'..=b'9' => Some(byte - b'0' + 52),
        b'+' => Some(62),
        b'/' => Some(63),
        _ => None,
    }
}

/// Why `byte` cannot be the character `place` of a group.
fn refused(byte: u8, place: usize) -> String {
    let shown = char::from(byte);
    let place = place + 1;
    match byte {
        ..=b' ' => format!(
            "Illegal white space character (code {byte:#x}) as character #{place} of 4-char base64 unit: can only used between units"
        ),
        b'=' => format!(
            "Unexpected padding character ('=') as character #{place} of 4-char base64 unit: padding only legal as 3rd or 4th character"
        ),
        _ if shown.is_control() => format!("Illegal character (code {byte:#x}) in base64 content"),
        _ => format!("Illegal character '{shown}' (code {byte:#x}) in base64 content"),
    }
}

#[cfg(test)]
mod tests;
