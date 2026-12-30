//! Which of two dates or times comes first, as the numbers that Java's `compareTo` gives.

use std::cmp::Ordering;

use super::{Local, Seconds, Time, Zone, civil::Civil};

const fn sign(of: Ordering) -> i64 {
    of as i64
}

/// `first`, or else what comes next.
fn or(first: i64, next: impl FnOnce() -> i64) -> i64 {
    if first == 0 { next() } else { first }
}

fn days(one: i64, other: i64) -> i64 {
    let (one, other) = (Civil::of(one), Civil::of(other));
    or(one.year - other.year, || {
        or(one.month - other.month, || one.day - other.day)
    })
}

fn locals(one: Local, other: Local) -> i64 {
    or(days(one.day, other.day), || {
        sign(one.nanos.cmp(&other.nanos))
    })
}

fn seconds(one: Seconds, other: Seconds) -> i64 {
    or(sign(one.seconds.cmp(&other.seconds)), || {
        one.nanos - other.nanos
    })
}

fn zones(one: &Zone, other: &Zone) -> i64 {
    let [one, other] = [one, other].map(|zone| super::text(&Time::Zone(zone.clone())));
    let mut letters = one.bytes().zip(other.bytes());
    let apart = letters.find(|(one, other)| one != other);
    apart.map_or_else(
        || i64::try_from(one.len()).unwrap_or(0) - i64::try_from(other.len()).unwrap_or(0),
        |(one, other)| i64::from(one) - i64::from(other),
    )
}

/// What `one.compareTo(other)` gives; nothing for values that Java does not compare.
pub(crate) fn compare(one: &Time, other: &Time) -> Option<i32> {
    let apart = match (one, other) {
        (Time::Date(one), Time::Date(other)) => days(*one, *other),
        (Time::Clock(one), Time::Clock(other)) => sign(one.cmp(other)),
        (Time::Local(one), Time::Local(other)) => locals(*one, *other),
        (Time::Offset(one, offset), Time::Offset(other, another)) if offset == another => {
            locals(*one, *other)
        }
        (Time::Offset(one, offset), Time::Offset(other, another)) => {
            let instants = seconds(one.instant(*offset), other.instant(*another));
            or(instants, || locals(*one, *other))
        }
        (Time::Zoned(one, offset, zone), Time::Zoned(other, another, second)) => {
            let instants = seconds(one.instant(*offset), other.instant(*another));
            or(instants, || {
                or(locals(*one, *other), || zones(zone, second))
            })
        }
        (Time::Instant(one), Time::Instant(other))
        | (Time::Duration(one), Time::Duration(other)) => seconds(*one, *other),
        (Time::Zone(Zone::Fixed(one)), Time::Zone(Zone::Fixed(other))) => {
            i64::from(*other) - i64::from(*one)
        }
        (Time::Old(one), Time::Old(other)) => sign(one.cmp(other)),
        (one, other) if one.class() == other.class() => one.named()?.1 - other.named()?.1,
        _ => return None,
    };
    i32::try_from(apart).ok()
}
