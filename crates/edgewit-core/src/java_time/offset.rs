//! Offsets as the letters `Z`, `X`, `x` and `O` read and write them.

use std::fmt::Write;

use super::read::digits;

/// How an offset is written: `GMT` before it, one digit for an hour below 10, colons, and which parts it may leave out.
#[derive(Debug, Clone, Copy)]
struct Form {
    /// What stands for no offset at all.
    zero: &'static str,
    has_colons: bool,
    /// Whether it has minutes: always, or only those that are not 0.
    has_minutes: bool,
    has_seconds: bool,
}

/// The form of `width` times `letter`.
fn form(letter: char, width: usize) -> Form {
    let (zero, has_colons, has_minutes, has_seconds) = match (letter, width) {
        ('Z', 1..=3) | ('x', 2) => ("+0000", false, true, false),
        ('X', 1) => ("Z", false, false, false),
        ('X', 2) => ("Z", false, true, false),
        ('X', 3) => ("Z", true, true, false),
        ('X', 4) => ("Z", false, true, true),
        ('x', 1) => ("+00", false, false, false),
        ('x', 3) => ("+00:00", true, true, false),
        ('x', 4) => ("+0000", false, true, true),
        ('x', _) => ("+00:00", true, true, true),
        _ => ("Z", true, true, true),
    };
    Form {
        zero,
        has_colons,
        has_minutes,
        has_seconds,
    }
}

/// Whether the letters stand for an offset after `GMT`, and whether that has all its digits.
fn localized(letter: char, width: usize) -> Option<bool> {
    match (letter, width) {
        ('O', 1) => Some(false),
        ('O' | 'Z', 4) => Some(true),
        _ => None,
    }
}

/// The offset at the start of `text` in milliseconds, and the text after it.
pub(super) fn read(letter: char, width: usize, text: &str) -> Option<(i64, &str)> {
    if let Some(is_full) = localized(letter, width) {
        return after_gmt(text.strip_prefix("GMT")?, is_full);
    }
    let form = form(letter, width);
    if let Some(rest) = text.strip_prefix(form.zero) {
        return Some((0, rest));
    }
    let (sign, rest) = sign(text)?;
    let (hours, rest) = digits(rest, 2, 2)?;
    let part = |rest| part(rest, form.has_colons);
    let (minutes, rest) = match part(rest) {
        Some(read) => read,
        None if form.has_minutes => return None,
        None => ("0", rest),
    };
    let (seconds, rest) = form
        .has_seconds
        .then(|| part(rest))
        .flatten()
        .unwrap_or(("0", rest));
    Some((sign * millis(hours, minutes, seconds)?, rest))
}

/// What follows `GMT`: nothing, or a sign, an hour of one or two digits, and minutes and seconds after colons.
fn after_gmt(text: &str, is_full: bool) -> Option<(i64, &str)> {
    let Some((sign, rest)) = sign(text) else {
        return Some((0, text));
    };
    let (hours, rest) = digits(rest, if is_full { 2 } else { 1 }, 2)?;
    let (minutes, rest) = match part(rest, true) {
        Some(read) => read,
        None if is_full => return None,
        None => ("0", rest),
    };
    let (seconds, rest) = part(rest, true).unwrap_or(("0", rest));
    // Java takes `GMT-1:75` for two hours and a quarter.
    let total = [hours, minutes, seconds]
        .iter()
        .try_fold(0, |total, part| {
            Some(total * 60 + part.parse::<i64>().ok()?)
        })?;
    Some((sign * up_to_18_hours(total)?, rest))
}

pub(super) fn sign(text: &str) -> Option<(i64, &str)> {
    match text.split_at_checked(1)? {
        ("+", rest) => Some((1, rest)),
        ("-", rest) => Some((-1, rest)),
        _ => None,
    }
}

/// The two digits of the minutes or the seconds.
pub(super) fn part(text: &str, has_colon: bool) -> Option<(&str, &str)> {
    let text = if has_colon {
        text.strip_prefix(':')?
    } else {
        text
    };
    digits(text, 2, 2)
}

/// The milliseconds of an offset; Java takes up to 18 hours.
pub(super) fn millis(hours: &str, minutes: &str, seconds: &str) -> Option<i64> {
    let [hours, minutes, seconds] = [hours, minutes, seconds].map(|part| part.parse::<i64>().ok());
    let (minutes, seconds) = (minutes?, seconds?);
    (minutes <= 59 && seconds <= 59).then_some(())?;
    up_to_18_hours((hours? * 60 + minutes) * 60 + seconds)
}

fn up_to_18_hours(seconds: i64) -> Option<i64> {
    (seconds <= 18 * 3600).then_some(seconds * 1000)
}

/// Writes `offset`, in milliseconds.
pub(super) fn write(out: &mut String, letter: char, width: usize, offset: i64) {
    let seconds = offset.abs() / 1000;
    let (hours, minutes, seconds) = (seconds / 3600, seconds / 60 % 60, seconds % 60);
    let sign = if offset < 0 { '-' } else { '+' };
    if let Some(is_full) = localized(letter, width) {
        out.push_str("GMT");
        let _ = match (offset, is_full) {
            (0, _) => Ok(()),
            (_, true) => write!(out, "{sign}{hours:02}:{minutes:02}"),
            (_, false) if (minutes, seconds) == (0, 0) => write!(out, "{sign}{hours}"),
            (_, false) => write!(out, "{sign}{hours}:{minutes:02}"),
        };
        if seconds != 0 {
            let _ = write!(out, ":{seconds:02}");
        }
        return;
    }
    let form = form(letter, width);
    let shown_seconds = if form.has_seconds { seconds } else { 0 };
    if (hours, minutes, shown_seconds) == (0, 0, 0) {
        out.push_str(form.zero);
        return;
    }
    let colon = if form.has_colons { ":" } else { "" };
    let _ = write!(out, "{sign}{hours:02}");
    if form.has_minutes || minutes != 0 {
        let _ = write!(out, "{colon}{minutes:02}");
    }
    if shown_seconds != 0 {
        let _ = write!(out, "{colon}{shown_seconds:02}");
    }
}
