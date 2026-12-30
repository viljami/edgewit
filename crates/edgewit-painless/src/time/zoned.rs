//! Dates and times in a time zone, whose rules whoever runs the script knows.

use super::{Local, SECOND, Seconds, Time, Zone, invalid};
use crate::{
    fault::{Fault, null},
    run::Run,
    value::Value,
};

/// Longer than clocks stay the same between two changes that are close to each other: far enough from one to be past it.
const AROUND: i64 = 86_400;

/// The seconds from UTC of `zone` at the second `at` since 1970.
pub(crate) fn offset_at(run: &mut Run<'_>, zone: &Zone, at: i64) -> Result<i32, Fault> {
    match zone {
        Zone::Fixed(offset) => Ok(*offset),
        Zone::Named(name) => {
            let offset = run.help("time.offset", &[Value::Text(name.clone()), Value::Long(at)])?;
            offset.as_int().ok_or_else(null)
        }
    }
}

/// The zone called `id`.
///
/// # Errors
///
/// Java's for one that is not known.
pub(crate) fn zone(run: &mut Run<'_>, id: &str) -> Result<Zone, Fault> {
    if id == "Z" || id.starts_with(['+', '-']) {
        return super::read::offset(id).map(Zone::Fixed);
    }
    let name = run.help("time.zone", &[Value::text(id)])?;
    Ok(Zone::Named(crate::value::show(&name).into()))
}

/// `ofInstant`: `at` in `zone`.
pub(crate) fn in_zone(run: &mut Run<'_>, at: Seconds, zone: Zone) -> Result<Time, Fault> {
    let offset = offset_at(run, &zone, at.seconds)?;
    let local = Local::of(moved(at.seconds, offset)?, at.nanos);
    super::Field::EpochDay.check(local.day)?;
    Ok(Time::Zoned(local, offset, zone))
}

/// `seconds` on clocks that are `offset` ahead.
pub(crate) fn moved(seconds: i64, offset: i32) -> Result<i64, Fault> {
    seconds
        .checked_add(offset.into())
        .ok_or_else(super::overflow)
}

/// `ofLocal`: `local` in `zone`. Of a time that clocks repeat, it is the one with the offset `preferred`, or else the earlier
/// one; one that they skip moves on by as much as they skip.
pub(crate) fn of_local(
    run: &mut Run<'_>,
    local: Local,
    zone: Zone,
    preferred: Option<i32>,
) -> Result<Time, Fault> {
    let [before, after] = offsets(run, local, &zone)?;
    let is_right = |run: &mut Run<'_>, offset: i32| {
        let at = local.instant(offset).seconds;
        offset_at(run, &zone, at).map(|found| found == offset)
    };
    let fits = [is_right(run, before)?, is_right(run, after)?];
    let offset = match fits {
        [true, true] if preferred == Some(after) => after,
        [true, _] => before,
        [false, true] => after,
        [false, false] => {
            let skipped = i64::from(after - before) * SECOND;
            let local = super::change::later(local, skipped.into())?;
            return Ok(Time::Zoned(local, after, zone));
        }
    };
    Ok(Time::Zoned(local, offset, zone))
}

/// The offsets that `zone` has before and after `local`, which differ if its clocks change around then.
fn offsets(run: &mut Run<'_>, local: Local, zone: &Zone) -> Result<[i32; 2], Fault> {
    let about = local.instant(0).seconds;
    Ok([
        offset_at(run, zone, about - AROUND)?,
        offset_at(run, zone, about + AROUND)?,
    ])
}

/// `withLaterOffsetAtOverlap`, or `withEarlierOffsetAtOverlap`.
pub(crate) fn at_overlap(run: &mut Run<'_>, of: &Time, is_later: bool) -> Result<Time, Fault> {
    let Time::Zoned(local, _, zone) = of else {
        return Err(null());
    };
    let [_, after] = offsets(run, *local, zone)?;
    of_local(run, *local, zone.clone(), is_later.then_some(after))
}

impl Time {
    /// The point in time, if it says which one it is.
    pub fn instant(&self) -> Option<Seconds> {
        match self {
            Self::Instant(at) => Some(*at),
            Self::Old(millis) => Some(Seconds::of_millis(millis.get())),
            _ => Some(self.local()?.instant(self.offset()?)),
        }
    }

    pub fn zone(&self) -> Option<Zone> {
        match self {
            Self::Zoned(.., zone) | Self::Zone(zone) => Some(zone.clone()),
            Self::Offset(_, offset) => Some(Zone::Fixed(*offset)),
            _ => None,
        }
    }

    /// The refusal to read `what` of this.
    pub(crate) fn lacks(&self, what: &str) -> Fault {
        invalid(format!(
            "Unable to obtain {what} from TemporalAccessor: {} of type {}",
            super::text(self),
            self.class()
        ))
    }
}
