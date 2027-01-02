//! `ZoneId` and `ZoneOffset`.

use super::{Time, compared, dates::lacks, kept, time};
use crate::{
    classes::{Listed, given::int},
    fault::{Fault, null},
    time::{Field, Zone, read, zoned},
    value::Value,
};

/// The farthest offset from UTC, in seconds.
pub(super) const FARTHEST: i32 = 64_800;

fn offset(seconds: i32) -> Value {
    kept(Time::Zone(Zone::Fixed(seconds)))
}

fn parts(of: &[Value]) -> Result<i32, Fault> {
    let mut parts = [0; 3];
    for (at, part) in parts.iter_mut().enumerate().take(of.len()) {
        *part = int(of, at)?;
    }
    read::offset_of(parts)
}

pub(in crate::classes) const CLASSES: &[Listed] = &[
    Listed {
        name: "java.time.ZoneId",
        has: &[
            ("static ZoneId from(TemporalAccessor)", |_, of| {
                let zone = time(of, 0)?.zone();
                let zone = zone.ok_or_else(|| lacks(&of[0], "ZoneId"))?;
                Ok(kept(Time::Zone(zone)))
            }),
            ("String getId()", |_, of| {
                Ok(Value::text(crate::time::text(time(of, 0)?)))
            }),
            ("ZoneId normalized()", |run, of| {
                let zone = time(of, 0)?.zone().ok_or_else(null)?;
                let is_fixed = run.help("time.fixed", &[of[0].clone()])?;
                Ok(match (&zone, is_fixed.as_int()) {
                    (Zone::Named(_), Some(seconds)) => offset(seconds),
                    _ => kept(Time::Zone(zone)),
                })
            }),
            ("static ZoneId of(String)", |run, of| {
                let id = super::formats::text(of)?;
                zoned::zone(run, &id).map(|zone| kept(Time::Zone(zone)))
            }),
            ("static ZoneId systemDefault()", |_, _| {
                Ok(kept(Time::Zone(Zone::Named("UTC".into()))))
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.ZoneOffset",
        is: &[
            "ZoneId",
            "TemporalAccessor",
            "TemporalAdjuster",
            "Comparable",
        ],
        has: &[
            ("int compareTo(ZoneOffset)", compared),
            ("static ZoneOffset from(TemporalAccessor)", |_, of| {
                let seconds = time(of, 0)?.offset();
                Ok(offset(seconds.ok_or_else(|| lacks(&of[0], "ZoneOffset"))?))
            }),
            ("int getTotalSeconds()", |_, of| {
                super::part(of, Field::OffsetSeconds)
            }),
            ("static ZoneOffset of(String)", |_, of| {
                read::offset(&super::formats::text(of)?).map(offset)
            }),
            ("static ZoneOffset ofHours(int)", |_, of| {
                parts(of).map(offset)
            }),
            ("static ZoneOffset ofHoursMinutes(int,int)", |_, of| {
                parts(of).map(offset)
            }),
            (
                "static ZoneOffset ofHoursMinutesSeconds(int,int,int)",
                |_, of| parts(of).map(offset),
            ),
            ("static ZoneOffset ofTotalSeconds(int)", |_, of| {
                read::checked_offset(int(of, 0)?).map(offset)
            }),
        ],
        constants: &[
            ("ZoneOffset MAX", || offset(FARTHEST)),
            ("ZoneOffset MIN", || offset(-FARTHEST)),
            ("ZoneOffset UTC", || offset(0)),
        ],
        ..Listed::PLAIN
    },
];
