//! The zones that `VV` and `z` read: ids such as `Europe/Helsinki`, `GMT` and `UTC` with or without an offset, bare
//! offsets, and for `z` short names such as `EST`.

use super::{
    Locale,
    offset::{millis, part, sign},
    read::digits,
};
use crate::aggs::zone::Zone;

/// Zones that Java 25 has no id for, and the time zone database has.
const NOT_JAVA: [&str; 5] = ["EST", "HST", "MST", "ROC", "Factory"];

/// The short names that Java 25 reads without a language, and the zones it takes them for.
const ROOT: [(&str, &str); 5] = [
    ("EDT", "America/New_York"),
    ("EEST", "Asia/Famagusta"),
    ("EST", "America/New_York"),
    ("ET", "America/New_York"),
    ("MSK", "Europe/Kirov"),
];

/// Those it reads in English, sorted. Java takes some for the first zone that ever had them: `BST` is Abidjan's.
const ENGLISH: [(&str, &str); 68] = [
    ("ACDT", "Australia/Adelaide"),
    ("ACST", "Australia/Adelaide"),
    ("ACT", "Australia/Adelaide"),
    ("ADT", "America/Halifax"),
    ("AEDT", "Australia/Sydney"),
    ("AEST", "Australia/Sydney"),
    ("AET", "Australia/Sydney"),
    ("AKDT", "America/Juneau"),
    ("AKST", "America/Juneau"),
    ("AKT", "America/Juneau"),
    ("AST", "America/Halifax"),
    ("AT", "America/Halifax"),
    ("AWDT", "Australia/Perth"),
    ("AWST", "Australia/Perth"),
    ("AWT", "Australia/Perth"),
    ("BST", "Africa/Abidjan"),
    ("CAT", "Africa/Maputo"),
    ("CDT", "America/Chicago"),
    ("CEST", "Europe/Paris"),
    ("CET", "Europe/Paris"),
    ("CST", "America/Chicago"),
    ("CT", "America/Chicago"),
    ("ChST", "Pacific/Guam"),
    ("EAT", "Africa/Nairobi"),
    ("EDT", "America/New_York"),
    ("EEST", "Asia/Famagusta"),
    ("EET", "Asia/Famagusta"),
    ("EST", "America/New_York"),
    ("ET", "America/New_York"),
    ("HADT", "Pacific/Honolulu"),
    ("HAST", "Pacific/Honolulu"),
    ("HAT", "Pacific/Honolulu"),
    ("HDT", "Pacific/Honolulu"),
    ("HKST", "Asia/Hong_Kong"),
    ("HKT", "Asia/Hong_Kong"),
    ("HST", "Pacific/Honolulu"),
    ("IDT", "Asia/Jerusalem"),
    ("IST", "Africa/Abidjan"),
    ("IT", "Asia/Jerusalem"),
    ("JDT", "Asia/Tokyo"),
    ("JST", "Asia/Tokyo"),
    ("JT", "Asia/Tokyo"),
    ("KDT", "Asia/Seoul"),
    ("KST", "Asia/Seoul"),
    ("KT", "Asia/Seoul"),
    ("MDT", "America/Denver"),
    ("MSK", "Europe/Kirov"),
    ("MST", "America/Denver"),
    ("MT", "America/Denver"),
    ("NDT", "America/St_Johns"),
    ("NST", "America/St_Johns"),
    ("NT", "America/St_Johns"),
    ("NZDT", "Pacific/Auckland"),
    ("NZST", "Pacific/Auckland"),
    ("NZT", "Pacific/Auckland"),
    ("PDT", "America/Los_Angeles"),
    ("PKST", "Asia/Karachi"),
    ("PKT", "Asia/Karachi"),
    ("PST", "America/Los_Angeles"),
    ("PT", "America/Los_Angeles"),
    ("SAST", "Africa/Johannesburg"),
    ("SST", "Pacific/Pago_Pago"),
    ("WAT", "Africa/Lagos"),
    ("WEST", "Atlantic/Canary"),
    ("WET", "Atlantic/Canary"),
    ("WIB", "Asia/Jakarta"),
    ("WIT", "Asia/Jayapura"),
    ("WITA", "Asia/Makassar"),
];

/// Whether [`read`] knows the short names of `locale`.
pub(super) fn has_names(locale: Locale) -> bool {
    locale == Locale::ROOT || locale.is_english
}

/// The zone at the start of `text`, by its short name too when there is a `locale`, and the text after it.
pub(super) fn read(text: &str, names: Option<Locale>) -> Option<(Zone, &str)> {
    if text.starts_with(['+', '-']) {
        return offset(text);
    }
    if let Some(rest) = text.strip_prefix("GMT0") {
        return Some((Zone::UTC, rest));
    }
    if let Some(rest) = ["UTC", "GMT", "UT"]
        .into_iter()
        .find_map(|prefix| text.strip_prefix(prefix))
        .filter(|rest| !rest.starts_with(|ch: char| ch.is_ascii_alphabetic()))
    {
        // `Z` and `+0` are no offset after it.
        return Some(offset(rest).unwrap_or((Zone::UTC, rest)));
    }
    let len = text
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || b"/_+-".contains(byte))
        .count();
    let known = (1..=len).rev().find_map(|len| {
        let (id, rest) = text.split_at(len);
        let zone = named(id).or_else(|| short(id, names?))?;
        Some((zone, rest))
    });
    known.or_else(|| Some((Zone::UTC, text.strip_prefix('Z')?)))
}

/// The zone with exactly this `id`.
fn named(id: &str) -> Option<Zone> {
    let zone = jiff::tz::db().get(id).ok()?;
    (zone.iana_name() == Some(id) && !NOT_JAVA.contains(&id)).then_some(Zone::Named(zone))
}

fn short(name: &str, locale: Locale) -> Option<Zone> {
    let names: &[(&str, &str)] = if locale == Locale::ROOT {
        &ROOT
    } else {
        &ENGLISH
    };
    let (_, id) = names.iter().find(|(known, _)| *known == name)?;
    named(id)
}

/// `+02:00` or `+02:00:30`.
fn offset(text: &str) -> Option<(Zone, &str)> {
    let (sign, rest) = sign(text)?;
    let (hours, rest) = digits(rest, 2, 2)?;
    let (minutes, rest) = part(rest, true)?;
    let (seconds, rest) = part(rest, true).unwrap_or(("0", rest));
    Some((Zone::Fixed(sign * millis(hours, minutes, seconds)?), rest))
}
