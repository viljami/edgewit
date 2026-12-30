//! Texts by their UTF-16 units, as Java counts them.

use std::cmp::Ordering;

use crate::fault::{Fault, thrown};

pub(super) fn len(of: &str) -> usize {
    if of.is_ascii() {
        return of.len();
    }
    of.encode_utf16().count()
}

pub(super) fn units(of: &str) -> Vec<u16> {
    of.encode_utf16().collect()
}

fn outside(why: String) -> Fault {
    thrown("StringIndexOutOfBoundsException", why)
}

pub(super) fn at(of: &str, at: i32) -> Result<u16, Fault> {
    let place = usize::try_from(at).ok();
    let unit = place.and_then(|place| {
        if of.is_ascii() {
            return of.as_bytes().get(place).map(|byte| u16::from(*byte));
        }
        of.encode_utf16().nth(place)
    });
    unit.ok_or_else(|| {
        let len = len(of);
        outside(format!("Index {at} out of bounds for length {len}"))
    })
}

/// The part from `from` up to `to`, or to the end.
pub(super) fn part(of: &str, from: i32, to: Option<i32>) -> Result<String, Fault> {
    let len = len(of);
    let end = to.unwrap_or_else(|| i32::try_from(len).unwrap_or(i32::MAX));
    let range = usize::try_from(from).ok().zip(usize::try_from(end).ok());
    let Some((start, stop)) = range.filter(|(start, stop)| start <= stop && *stop <= len) else {
        return Err(outside(format!(
            "Range [{from}, {end}) out of bounds for length {len}"
        )));
    };
    if of.is_ascii() {
        return Ok(of[start..stop].to_owned());
    }
    Ok(String::from_utf16_lossy(&units(of)[start..stop]))
}

/// The unit at which byte `at` of `of` stands.
pub(super) fn unit_of(of: &str, at: usize) -> usize {
    len(&of[..at])
}

/// The byte at which unit `at` stands, or the end.
pub(super) fn byte_of(of: &str, at: usize) -> usize {
    if of.is_ascii() {
        return at.min(of.len());
    }
    let mut left = at;
    for (byte, letter) in of.char_indices() {
        if left == 0 {
            return byte;
        }
        left = left.saturating_sub(letter.len_utf16());
    }
    of.len()
}

/// Where `part` is first, from unit `from` on, or -1.
pub(super) fn find(of: &str, part: &str, from: i32) -> i32 {
    let start = byte_of(of, usize::try_from(from).unwrap_or(0));
    let found = of[start..].find(part).map(|at| unit_of(of, start + at));
    found.map_or(-1, |at| i32::try_from(at).unwrap_or(-1))
}

/// Where `part` is last, starting at unit `until` or before it, or -1.
pub(super) fn find_last(of: &str, part: &str, until: Option<i32>) -> i32 {
    let last = until.map(|until| usize::try_from(until).ok());
    let until = match last {
        Some(None) => return -1,
        Some(Some(until)) => byte_of(of, until).saturating_add(part.len()).min(of.len()),
        None => of.len(),
    };
    let mut end = until;
    while !of.is_char_boundary(end) {
        end += 1;
    }
    let found = of[..end].rfind(part).map(|at| unit_of(of, at));
    found.map_or(-1, |at| i32::try_from(at).unwrap_or(-1))
}

/// Java's `compareTo`: the difference of the first units that differ, or of the lengths.
pub(super) fn difference(one: &str, two: &str) -> i32 {
    let (one, two) = (units(one), units(two));
    let differs = one
        .iter()
        .zip(&two)
        .find(|(one, two)| one.cmp(two) != Ordering::Equal);
    if let Some((one, two)) = differs {
        return i32::from(*one) - i32::from(*two);
    }
    let len = |of: &[u16]| i32::try_from(of.len()).unwrap_or(i32::MAX);
    len(&one) - len(&two)
}

/// Java's lower case of each letter's upper case, by which it compares without case.
pub(super) fn folded(of: &str) -> String {
    let lower = |letter: char| {
        let mut upper = letter.to_uppercase();
        let one = upper.next().filter(|_| upper.next().is_none());
        let mut lower = one.unwrap_or(letter).to_lowercase();
        let first = lower.next().filter(|_| lower.next().is_none());
        first.or(one).unwrap_or(letter)
    };
    of.chars().map(lower).collect()
}

/// The code point at unit `place`, joined with the half after it.
pub(super) fn code_point(of: &str, place: i32) -> Result<i32, Fault> {
    let first = at(of, place)?;
    let whole = |unit: u16| i32::from(unit);
    if !(0xD800..0xDC00).contains(&first) {
        return Ok(whole(first));
    }
    let second = at(of, place + 1).unwrap_or(0);
    let joined = char::decode_utf16([first, second])
        .next()
        .and_then(Result::ok);
    let joined = joined.map(|letter| u32::from(letter).cast_signed());
    Ok(joined.unwrap_or_else(|| whole(first)))
}

/// Java's `trim`: everything up to the space goes.
pub(super) fn trimmed(of: &str) -> &str {
    of.trim_matches(|letter| letter <= ' ')
}

pub(super) fn from_units(of: &[u16]) -> String {
    String::from_utf16_lossy(of)
}
