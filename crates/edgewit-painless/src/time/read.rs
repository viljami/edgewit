//! Reading dates and times as ISO 8601 writes them.

use super::{Field, Local, SECOND, Seconds, civil::Civil, invalid};
use crate::fault::{Fault, thrown};

/// How much of a text an error shows.
const SHOWN: usize = 64;

/// A text, and how far it is read.
pub(crate) struct Reader<'a> {
    text: &'a str,
    at: usize,
}

fn refused(text: &str, why: &str) -> Fault {
    let shown: String = text.chars().take(SHOWN).collect();
    let more = if text.chars().count() > SHOWN {
        "..."
    } else {
        ""
    };
    let why = format!("Text '{shown}{more}' could not be parsed{why}");
    thrown("DateTimeParseException", why)
}

/// The refusal of `text` because of what stands at `at`.
pub(crate) fn wrong_at(text: &str, at: usize) -> Fault {
    let at = text
        .get(..at)
        .map_or(at, |before| before.encode_utf16().count());
    refused(text, &format!(" at index {at}"))
}

/// The refusal of `text`, which goes on at `at` when everything is read.
pub(crate) fn unread_from(text: &str, at: usize) -> Fault {
    let before = text.get(..at).unwrap_or_default();
    let at = before.encode_utf16().count();
    refused(text, &format!(", unparsed text found at index {at}"))
}

/// The refusal of `text`, whose parts make nothing.
pub(crate) fn unfit(text: &str, why: &str) -> Fault {
    refused(text, &format!(": {why}"))
}

impl<'a> Reader<'a> {
    pub(crate) const fn new(text: &'a str) -> Self {
        Self { text, at: 0 }
    }

    fn wrong(&self) -> Fault {
        wrong_at(self.text, self.at)
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.at).copied()
    }

    /// Reads `letter`, in either case.
    fn takes(&mut self, letter: u8) -> bool {
        let is_it = self
            .peek()
            .is_some_and(|next| next.eq_ignore_ascii_case(&letter));
        self.at += usize::from(is_it);
        is_it
    }

    fn must(&mut self, letter: u8) -> Result<(), Fault> {
        if self.takes(letter) {
            Ok(())
        } else {
            Err(self.wrong())
        }
    }

    /// A number of at least `least` digits and at most `most`.
    fn number(&mut self, least: usize, most: usize) -> Result<i64, Fault> {
        let rest = self.text.as_bytes().get(self.at..).unwrap_or_default();
        let digits = rest.iter().take(most);
        let count = digits.take_while(|digit| digit.is_ascii_digit()).count();
        if count < least {
            return Err(self.wrong());
        }
        let digits = &rest[..count];
        self.at += count;
        Ok(digits
            .iter()
            .fold(0, |sum, digit| sum * 10 + i64::from(digit - b'0')))
    }

    /// The end of the text.
    ///
    /// # Errors
    ///
    /// For what is left of it.
    pub(crate) fn end(&self) -> Result<(), Fault> {
        if self.at == self.text.len() {
            return Ok(());
        }
        Err(unread_from(self.text, self.at))
    }

    fn fits<T>(&self, of: Result<T, Fault>) -> Result<T, Fault> {
        of.map_err(|error| unfit(self.text, &error.why.unwrap_or_default()))
    }

    /// `2024-02-29`: the parts, for they are checked once everything is read.
    fn date(&mut self) -> Result<Civil, Fault> {
        let start = self.at;
        let sign = self.peek().filter(|sign| b"+-".contains(sign));
        self.at += usize::from(sign.is_some());
        let year = self.number(4, 10).map_err(|_| wrong_at(self.text, start))?;
        let is_long = self.at - start > 4 + usize::from(sign.is_some());
        // A year of more than four digits has a sign, and only such a year has a `+`.
        if sign.is_none() && is_long || sign == Some(b'+') && !is_long {
            return Err(wrong_at(self.text, start));
        }
        self.must(b'-')?;
        let month = self.number(2, 2)?;
        self.must(b'-')?;
        let day = self.number(2, 2)?;
        let year = if sign == Some(b'-') { -year } else { year };
        Ok(Civil { year, month, day })
    }

    /// `12:34`, `12:34:56` or `12:34:56.789`.
    fn clock(&mut self, needs_seconds: bool) -> Result<[i64; 4], Fault> {
        let hour = self.number(2, 2)?;
        self.must(b':')?;
        let minute = self.number(2, 2)?;
        let before = self.at;
        let mut parts = [hour, minute, 0, 0];
        if needs_seconds {
            self.must(b':')?;
        } else if !self.takes(b':') {
            return Ok(parts);
        }
        match self.number(2, 2) {
            Ok(second) => parts[2] = second,
            Err(error) if needs_seconds => return Err(error),
            Err(_) => {
                self.at = before;
                return Ok(parts);
            }
        }
        if self.takes(b'.') {
            let start = self.at;
            let digits = self.number(0, 9)?;
            let left = 9_u32.saturating_sub(u32::try_from(self.at - start).unwrap_or(9));
            parts[3] = digits * 10_i64.pow(left);
        }
        Ok(parts)
    }

    /// `Z`, `+02:00` or `+02:00:30`, and if it `may_be_short` also `+02`.
    fn offset(&mut self, may_be_short: bool) -> Result<i32, Fault> {
        if self.takes(b'Z') {
            return Ok(0);
        }
        let start = self.at;
        let sign = match self.peek() {
            Some(b'+') => 1,
            Some(b'-') => -1,
            _ => return Err(self.wrong()),
        };
        self.at += 1;
        let mut read = || {
            let hours = self.number(2, 2)?;
            let Some(minutes) = self.next_part() else {
                return if may_be_short {
                    Ok(hours * 3600)
                } else {
                    Err(self.wrong())
                };
            };
            let seconds = self.next_part().unwrap_or(0);
            Ok::<_, Fault>(hours * 3600 + minutes * 60 + seconds)
        };
        let whole = read().map_err(|_| wrong_at(self.text, start))?;
        i32::try_from(sign * whole).map_err(|_| wrong_at(self.text, start))
    }

    /// Two digits after a colon, if both are there.
    fn next_part(&mut self) -> Option<i64> {
        let start = self.at;
        let part = self.takes(b':').then(|| self.number(2, 2).ok()).flatten();
        if part.is_none() {
            self.at = start;
        }
        part
    }

    pub(crate) fn whole_date(&mut self) -> Result<i64, Fault> {
        let date = self.date()?;
        self.end()?;
        self.fits(checked_date(date))
    }

    pub(crate) fn whole_clock(&mut self) -> Result<i64, Fault> {
        let clock = self.clock(false)?;
        self.end()?;
        self.fits(checked_clock(clock))
    }

    pub(crate) fn whole_local(&mut self) -> Result<Local, Fault> {
        let parts = self.local(false)?;
        self.end()?;
        self.fits(checked_local(parts))
    }

    fn local(&mut self, needs_seconds: bool) -> Result<(Civil, [i64; 4]), Fault> {
        let date = self.date()?;
        self.must(b'T')?;
        Ok((date, self.clock(needs_seconds)?))
    }

    /// A moment, which alone may be at `24:00:00` or in a leap second.
    pub(crate) fn whole_instant(&mut self) -> Result<Seconds, Fault> {
        let (date, mut clock) = self.local(true)?;
        let offset = self.offset(false)?;
        self.end()?;
        let mut days = 0;
        if clock == [24, 0, 0, 0] {
            clock[0] = 0;
            days = 1;
        } else if clock[..3] == [23, 59, 60] {
            clock[2] = 59;
        }
        let mut local = self.fits(checked_local((date, clock)))?;
        local.day += days;
        Ok(local.instant(offset))
    }

    /// With an offset, and with `takes_zone` maybe a zone after it.
    pub(crate) fn whole_offset(
        &mut self,
        takes_zone: bool,
    ) -> Result<(Local, i32, Option<&'a str>), Fault> {
        let parts = self.local(false)?;
        let offset = self.offset(true)?;
        let mut zone = None;
        if takes_zone
            && let Some(rest) = self.text[self.at..].strip_prefix('[')
            && let Some(end) = rest.find(']')
        {
            zone = Some(&rest[..end]);
            self.at += end + 2;
        }
        self.end()?;
        let local = self.fits(checked_local(parts))?;
        Ok((local, offset, zone))
    }
}

fn checked_date(of: Civil) -> Result<i64, Fault> {
    Civil::checked(of.year, of.month, of.day).map(Civil::days)
}

fn checked_local((date, clock): (Civil, [i64; 4])) -> Result<Local, Fault> {
    // The time is looked at first, as Java does.
    let nanos = checked_clock(clock)?;
    Ok(Local {
        day: checked_date(date)?,
        nanos,
    })
}

/// The nanoseconds since midnight of an hour, a minute, a second and nanoseconds.
pub(crate) fn checked_clock([hour, minute, second, nanos]: [i64; 4]) -> Result<i64, Fault> {
    Field::HourOfDay.check(hour)?;
    Field::MinuteOfHour.check(minute)?;
    Field::SecondOfMinute.check(second)?;
    Field::NanoOfSecond.check(nanos)?;
    Ok((hour * 3600 + minute * 60 + second) * SECOND + nanos)
}

/// `ZoneOffset.of(id)`: `Z`, `+2`, `+02`, `+02:00`, `+0200`, `+02:00:30` or `+020030`.
pub(crate) fn offset(id: &str) -> Result<i32, Fault> {
    if id == "Z" {
        return Ok(0);
    }
    let mut id: Vec<char> = id.chars().collect();
    if id.len() == 2 {
        id.insert(1, '0');
    }
    let unread = |why: &str| {
        let id: String = id.iter().collect();
        Err(invalid(format!("Invalid ID for ZoneOffset, {why}: {id}")))
    };
    // Where each number starts, and whether a colon has to be before it.
    let places: &[(usize, bool)] = match id.len() {
        3 => &[(1, false)],
        5 => &[(1, false), (3, false)],
        6 => &[(1, false), (4, true)],
        7 => &[(1, false), (3, false), (5, false)],
        9 => &[(1, false), (4, true), (7, true)],
        _ => return unread("invalid format"),
    };
    let mut numbers = [0; 3];
    for (number, &(at, after_colon)) in numbers.iter_mut().zip(places) {
        if after_colon && id[at - 1] != ':' {
            return unread("colon not found when expected");
        }
        for letter in &id[at..at + 2] {
            let Some(digit) = letter.to_digit(10) else {
                return unread("non numeric characters found");
            };
            *number = *number * 10 + digit.cast_signed();
        }
    }
    let sign = match id[0] {
        '+' => 1,
        '-' => -1,
        _ => return unread("plus/minus not found when expected"),
    };
    offset_of(numbers.map(|part| sign * part))
}

/// The seconds from UTC of hours, minutes and seconds, which have the same sign.
pub(crate) fn offset_of([hours, minutes, seconds]: [i32; 3]) -> Result<i32, Fault> {
    if hours.abs() > 18 {
        return Err(invalid(format!(
            "Zone offset hours not in valid range: value {hours} is not in the range -18 to 18"
        )));
    }
    let mixed = |of: i32, other: i32| of > 0 && other < 0 || of < 0 && other > 0;
    if mixed(hours, minutes) || mixed(hours, seconds) {
        let sign = if hours > 0 { "positive" } else { "negative" };
        return Err(invalid(format!(
            "Zone offset minutes and seconds must be {sign} because hours is {sign}"
        )));
    }
    if mixed(minutes, seconds) {
        let why = "Zone offset minutes and seconds must have the same sign";
        return Err(invalid(why));
    }
    for (name, value) in [("minutes", minutes), ("seconds", seconds)] {
        if value.abs() > 59 {
            return Err(invalid(format!(
                "Zone offset {name} not in valid range: value {value} is not in the range -59 to 59"
            )));
        }
    }
    checked_offset(hours * 3600 + minutes * 60 + seconds)
}

pub(crate) fn checked_offset(seconds: i32) -> Result<i32, Fault> {
    if seconds.abs() > 64_800 {
        return Err(invalid("Zone offset not in valid range: -18:00 to +18:00"));
    }
    Ok(seconds)
}

/// A number with a sign of its own, from the start of `text`, before `letter`.
fn part(text: &str, letter: char) -> Option<(i64, &str)> {
    let (number, rest) = text.split_once([letter, letter.to_ascii_lowercase()])?;
    let digits = number.strip_prefix(['+', '-']).unwrap_or(number);
    let is_number = !digits.is_empty() && digits.bytes().all(|digit| digit.is_ascii_digit());
    Some((is_number.then(|| number.parse().ok()).flatten()?, rest))
}

/// `sign` before a `P`, and what follows.
fn started(text: &str) -> Option<(i64, &str)> {
    let (sign, rest) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    Some((sign, rest.strip_prefix(['P', 'p'])?))
}

/// `Duration.parse(text)`
pub(crate) fn duration(text: &str) -> Result<Seconds, Fault> {
    let refused = || {
        let why = "Text cannot be parsed to a Duration";
        thrown("DateTimeParseException", why)
    };
    let read = || {
        let (sign, mut rest) = started(text)?;
        let mut nanos = 0_i128;
        let mut found = false;
        let mut add = |rest: &mut &str, letter: char, seconds: i64| {
            if let Some((count, left)) = part(rest, letter) {
                nanos += i128::from(count) * i128::from(seconds) * i128::from(SECOND);
                *rest = left;
                found = true;
            }
        };
        add(&mut rest, 'D', 86_400);
        if let Some(clock) = rest.strip_prefix(['T', 't']) {
            rest = clock;
            if rest.is_empty() {
                return None;
            }
            add(&mut rest, 'H', 3600);
            add(&mut rest, 'M', 60);
        }
        if let Some(seconds) = rest.strip_suffix(['S', 's']) {
            let (whole, fraction) = seconds.split_once(['.', ',']).unwrap_or((seconds, ""));
            let digits = whole.strip_prefix(['+', '-']).unwrap_or(whole);
            let all_digits = |of: &str| of.bytes().all(|digit| digit.is_ascii_digit());
            if digits.is_empty()
                || fraction.len() > 9
                || !all_digits(digits)
                || !all_digits(fraction)
            {
                return None;
            }
            let part: i64 = format!("{fraction:0<9}").parse().ok()?;
            let part = if whole.starts_with('-') { -part } else { part };
            let whole: i64 = whole.parse().ok()?;
            nanos += i128::from(whole) * i128::from(SECOND) + i128::from(part);
            return Some(nanos * i128::from(sign));
        }
        (rest.is_empty() && found).then_some(nanos * i128::from(sign))
    };
    Seconds::of(read().ok_or_else(refused)?)
}

/// `Period.parse(text)`
pub(crate) fn period(text: &str) -> Result<[i32; 3], Fault> {
    let read = || {
        let (sign, mut rest) = started(text)?;
        let mut counts = [0_i64; 4];
        let mut found = false;
        for (count, letter) in counts.iter_mut().zip(['Y', 'M', 'W', 'D']) {
            if let Some((number, left)) = part(rest, letter) {
                (*count, rest) = (number * sign, left);
                found = true;
            }
        }
        let [years, months, weeks, days] = counts;
        let days = weeks.checked_mul(7)?.checked_add(days)?;
        let parts = [years, months, days].map(|part| i32::try_from(part).ok());
        (rest.is_empty() && found).then_some([parts[0]?, parts[1]?, parts[2]?])
    };
    read().ok_or_else(|| {
        let why = "Text cannot be parsed to a Period";
        thrown("DateTimeParseException", why)
    })
}
