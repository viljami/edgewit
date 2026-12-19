//! Java `DateTimeFormatter` patterns, as the `date` processor reads and writes dates with them: `yyyy`, `MM`, `MMM`
//! (`Jan`), `MMMM` (`January`), `dd`, `HH`, `hh` with `a`, `mm`, `ss`, `S` to `SSSSSSSSS`, `EEE` (`Mon`), `Z`
//! (`+0200`), `X` to `XXX` (`Z` or `+02:00`) and quoted text.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/time/format/DateTimeFormatter.html>

use std::fmt::Write;

use crate::date_format::{civil_from_days, days_from_civil};

const MILLIS_PER_DAY: i64 = 86_400_000;
const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// One piece of a pattern: a letter repeated `width` times, or literal text.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Field(char, usize),
    Text(String),
}

/// A parsed pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern(Vec<Token>);

/// A date read from text: an instant when the text names its offset, else a local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parsed {
    /// Epoch milliseconds.
    Instant(i64),
    /// Epoch milliseconds, and the offset in milliseconds the text named.
    Offset(i64, i64),
    /// Local epoch milliseconds: the time as if it were UTC.
    Local(i64),
}

impl Pattern {
    /// Parses `pattern`; `None` for a letter Edgewit does not read or write.
    #[must_use]
    pub fn new(pattern: &str) -> Option<Self> {
        let mut tokens = Vec::new();
        let mut chars = pattern.chars().peekable();
        while let Some(ch) = chars.next() {
            if ch == '\'' {
                let text: String = chars.by_ref().take_while(|ch| *ch != '\'').collect();
                // `''` is a quote.
                tokens.push(Token::Text(if text.is_empty() {
                    "'".to_owned()
                } else {
                    text
                }));
            } else if ch.is_ascii_alphabetic() {
                if !"yuMdHhamsSEZXD".contains(ch) {
                    return None;
                }
                let mut width = 1;
                while chars.peek() == Some(&ch) {
                    chars.next();
                    width += 1;
                }
                tokens.push(Token::Field(ch, width));
            } else {
                tokens.push(Token::Text(ch.to_string()));
            }
        }
        Some(Self(tokens))
    }

    /// `millis` written as local time `offset` milliseconds from UTC.
    #[must_use]
    pub fn format(&self, millis: i64, offset: i64) -> String {
        let local = millis + offset;
        let days = local.div_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let of_day = local.rem_euclid(MILLIS_PER_DAY);
        let hour = of_day / 3_600_000;
        let mut out = String::new();
        for token in &self.0 {
            let (ch, width) = match token {
                Token::Text(text) => {
                    out.push_str(text);
                    continue;
                }
                Token::Field(ch, width) => (*ch, *width),
            };
            let number = match ch {
                'y' | 'u' if width == 2 => year.rem_euclid(100),
                'y' | 'u' => year,
                'M' if width >= 3 => {
                    out.push_str(name(MONTHS[month as usize - 1], width));
                    continue;
                }
                'M' => i64::from(month),
                'd' => i64::from(day),
                'D' => days - days_from_civil(year, 1, 1) + 1,
                'H' => hour,
                'h' => (hour + 11) % 12 + 1,
                'a' => {
                    out.push_str(if hour < 12 { "AM" } else { "PM" });
                    continue;
                }
                'm' => of_day / 60_000 % 60,
                's' => of_day / 1000 % 60,
                'S' => {
                    let millis = format!("{:03}000000", of_day % 1000);
                    out.push_str(&millis[..width.min(9)]);
                    continue;
                }
                'E' => {
                    // 1970-01-01 was a Thursday.
                    let weekday = usize::try_from((days + 3).rem_euclid(7)).unwrap_or(0);
                    out.push_str(name(DAYS[weekday], width));
                    continue;
                }
                'Z' => {
                    write_offset(&mut out, offset, false, false);
                    continue;
                }
                _ => {
                    write_offset(&mut out, offset, width >= 3, true);
                    continue;
                }
            };
            let _ = write!(out, "{number:0width$}");
        }
        out
    }

    /// `text` read with the pattern, `None` when it does not match.
    #[must_use]
    pub fn parse(&self, text: &str) -> Option<Parsed> {
        let mut date = (1970_i64, 1_u32, 1_u32);
        let (mut hour, mut minute, mut second, mut nanos) = (0_i64, 0_i64, 0_i64, 0_i64);
        let mut pm = None;
        let mut offset = None;
        let mut rest = text;
        for token in &self.0 {
            match token {
                Token::Text(literal) => rest = rest.strip_prefix(literal.as_str())?,
                Token::Field(ch, width) => {
                    let (ch, width) = (*ch, *width);
                    match ch {
                        'M' if width >= 3 => {
                            let (at, len) = find_name(rest, &MONTHS, width)?;
                            date.1 = u32::try_from(at + 1).ok()?;
                            rest = &rest[len..];
                        }
                        'E' => {
                            let (_, len) = find_name(rest, &DAYS, width)?;
                            rest = &rest[len..];
                        }
                        'a' => {
                            let upper = rest.get(..2)?.to_ascii_uppercase();
                            pm = Some(match upper.as_str() {
                                "AM" => false,
                                "PM" => true,
                                _ => return None,
                            });
                            rest = &rest[2..];
                        }
                        'Z' | 'X' => {
                            let (value, len) = read_offset(rest, ch == 'X')?;
                            offset = Some(value);
                            rest = &rest[len..];
                        }
                        'S' => {
                            let digits = rest.get(..width)?;
                            if !digits.bytes().all(|byte| byte.is_ascii_digit()) {
                                return None;
                            }
                            let scaled = format!("{digits:0<9}");
                            nanos = scaled[..9].parse().ok()?;
                            rest = &rest[width..];
                        }
                        _ => {
                            // A single letter reads up to the usual number of digits; a run of letters reads exactly
                            // that many, except a year, which may be longer.
                            let most = match (ch, width) {
                                ('y' | 'u', 1 | 4) => 9,
                                (_, 1) => 2,
                                (_, width) => width,
                            };
                            let len = rest
                                .bytes()
                                .take(most)
                                .take_while(u8::is_ascii_digit)
                                .count();
                            if len == 0 || (width > 1 && len < width && !matches!(ch, 'y' | 'u')) {
                                return None;
                            }
                            let value: i64 = rest[..len].parse().ok()?;
                            rest = &rest[len..];
                            match ch {
                                'y' | 'u' if width == 2 => date.0 = 2000 + value,
                                'y' | 'u' => date.0 = value,
                                'M' => date.1 = u32::try_from(value).ok()?,
                                'd' => date.2 = u32::try_from(value).ok()?,
                                'H' | 'h' => hour = value,
                                'm' => minute = value,
                                's' => second = value,
                                _ => return None,
                            }
                        }
                    }
                }
            }
        }
        if !rest.is_empty() {
            return None;
        }
        if let Some(pm) = pm {
            hour = hour % 12 + if pm { 12 } else { 0 };
        }
        let (year, month, day) = date;
        if !(1..=12).contains(&month) || hour > 23 || minute > 59 || second > 59 {
            return None;
        }
        let days = days_from_civil(year, month, day);
        if civil_from_days(days) != (year, month, day) {
            return None;
        }
        let local =
            days * MILLIS_PER_DAY + ((hour * 60 + minute) * 60 + second) * 1000 + nanos / 1_000_000;
        Some(match offset {
            Some(offset) => Parsed::Offset(local - offset, offset),
            None => Parsed::Local(local),
        })
    }
}

/// A month or day name as `width` letters ask: three letters for up to `MMM`, the whole name for more.
fn name(full: &str, width: usize) -> &str {
    if width >= 4 { full } else { &full[..3] }
}

/// The position and length of the name in `names` that `text` starts with.
fn find_name(text: &str, names: &[&str], width: usize) -> Option<(usize, usize)> {
    names.iter().enumerate().find_map(|(at, full)| {
        let wanted = name(full, width);
        text.get(..wanted.len())
            .filter(|start| start.eq_ignore_ascii_case(wanted))
            .map(|_| (at, wanted.len()))
    })
}

/// Writes `offset` as `+0200`, or as `+02:00` when `colon`; `Z` for zero when `zulu`.
fn write_offset(out: &mut String, offset: i64, colon: bool, zulu: bool) {
    if offset == 0 && zulu {
        out.push('Z');
        return;
    }
    let sign = if offset < 0 { '-' } else { '+' };
    let minutes = offset.abs() / 60_000;
    let separator = if colon { ":" } else { "" };
    let _ = write!(
        out,
        "{sign}{:02}{separator}{:02}",
        minutes / 60,
        minutes % 60
    );
}

/// An offset at the start of `text` (`Z` too when `zulu`), in milliseconds, and its length.
fn read_offset(text: &str, zulu: bool) -> Option<(i64, usize)> {
    if zulu && text.starts_with('Z') {
        return Some((0, 1));
    }
    let sign = match text.bytes().next()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits: String = text[1..]
        .chars()
        .take_while(|ch| ch.is_ascii_digit() || *ch == ':')
        .collect();
    let plain = digits.replace(':', "");
    if !(plain.len() == 2 || plain.len() == 4) {
        return None;
    }
    let hours: i64 = plain[..2].parse().ok()?;
    let minutes: i64 = plain
        .get(2..)
        .filter(|rest| !rest.is_empty())
        .map_or(Some(0), |rest| rest.parse().ok())?;
    Some((sign * (hours * 60 + minutes) * 60_000, 1 + digits.len()))
}

#[cfg(test)]
mod tests;
