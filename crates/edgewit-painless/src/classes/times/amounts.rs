//! `Duration` and `Period`.

use super::{Time, compared, kept, parents::number, time, unit};
use crate::{
    classes::{Done, Listed, Native, given::int},
    fault::{Fault, null, thrown},
    run::Run,
    time::{Field, Seconds, Unit, change, long, overflow, read, unsupported, until},
    value::{ListKind, Object, Value},
};

fn length(of: &[Value], at: usize) -> Result<Seconds, Fault> {
    match time(of, at)? {
        Time::Duration(length) => Ok(*length),
        _ => Err(null()),
    }
}

fn duration(nanos: i128) -> Done {
    Seconds::of(nanos).map(|length| kept(Time::Duration(length)))
}

/// `count` of `unit` in nanoseconds; Java refuses units whose lengths differ, but for days.
fn times(count: i64, unit: Unit) -> Result<i128, Fault> {
    let one = unit.nanos().ok_or_else(|| {
        let why = "Unit must not have an estimated duration";
        thrown("UnsupportedTemporalTypeException", why)
    })?;
    Ok(i128::from(count) * i128::from(one))
}

fn sum(of: &[Value], more: i128) -> Done {
    duration(length(of, 0)?.whole() + more)
}

macro_rules! count {
    (+ $unit:expr) => {
        |_, of| sum(of, times(number(of, 1)?, $unit)?)
    };
    (- $unit:expr) => {
        |_, of| sum(of, -times(number(of, 1)?, $unit)?)
    };
}

macro_rules! of_unit {
    ($unit:expr) => {
        |_, of| duration(times(number(of, 0)?, $unit)?)
    };
}

macro_rules! whole {
    ($unit:expr) => {
        |_, of| {
            let one = times(1, $unit)?;
            long(length(of, 0)?.whole().div_euclid(one)).map(Value::Long)
        }
    };
}

/// Whole days, hours or minutes, towards 0: Java divides the seconds.
macro_rules! part {
    ($unit:expr) => {
        |_, of| {
            let one = $unit.duration().seconds;
            Ok(Value::Long(length(of, 0)?.seconds / one))
        }
    };
}

fn between(run: &mut Run<'_>, of: &[Value]) -> Done {
    let (from, to) = (time(of, 0)?, time(of, 1)?);
    let seconds = until::until(run, from, to, Unit::Seconds)?;
    let nanos = until::until(run, from, to, Unit::Nanos);
    match nanos {
        Ok(nanos) => duration(nanos.into()),
        // Too many for a `long`: the seconds do.
        Err(_) => duration(times(seconds, Unit::Seconds)?),
    }
}

const DURATION: &[(&str, Native)] = &[
    ("Duration abs()", |_, of| {
        duration(length(of, 0)?.whole().abs())
    }),
    ("static Duration between(Temporal,Temporal)", between),
    ("int compareTo(Duration)", compared),
    ("Duration dividedBy(long)", |_, of| match number(of, 1)? {
        0 => Err(thrown("ArithmeticException", "Cannot divide by zero")),
        by => duration(length(of, 0)?.whole() / i128::from(by)),
    }),
    (
        "static Duration from(TemporalAmount)",
        |_, of| match time(of, 0)? {
            length @ Time::Duration(_) => Ok(kept(length.clone())),
            Time::Period([0, 0, 0]) => duration(0),
            _ => Err(thrown(
                "UnsupportedTemporalTypeException",
                "Unit must not have an estimated duration",
            )),
        },
    ),
    ("int getNano()", |_, of| {
        change::to_int(length(of, 0)?.nanos).map(Value::Int)
    }),
    ("long getSeconds()", |_, of| {
        Ok(Value::Long(length(of, 0)?.seconds))
    }),
    ("boolean isNegative()", |_, of| {
        Ok(Value::Bool(length(of, 0)?.seconds < 0))
    }),
    ("boolean isZero()", |_, of| {
        Ok(Value::Bool(length(of, 0)?.whole() == 0))
    }),
    ("Duration minus(Duration)", |_, of| {
        sum(of, -length(of, 1)?.whole())
    }),
    ("Duration minus(long,TemporalUnit)", |_, of| {
        sum(of, -times(number(of, 1)?, unit(of, 2)?)?)
    }),
    ("Duration minusDays(long)", count!(-Unit::Days)),
    ("Duration minusHours(long)", count!(-Unit::Hours)),
    ("Duration minusMillis(long)", count!(-Unit::Millis)),
    ("Duration minusMinutes(long)", count!(-Unit::Minutes)),
    ("Duration minusNanos(long)", count!(-Unit::Nanos)),
    ("Duration minusSeconds(long)", count!(-Unit::Seconds)),
    ("Duration multipliedBy(long)", |_, of| {
        let product = length(of, 0)?.whole().checked_mul(number(of, 1)?.into());
        duration(product.ok_or_else(overflow)?)
    }),
    ("Duration negated()", |_, of| {
        duration(-length(of, 0)?.whole())
    }),
    ("static Duration of(long,TemporalUnit)", |_, of| {
        duration(times(number(of, 0)?, unit(of, 1)?)?)
    }),
    ("static Duration ofDays(long)", of_unit!(Unit::Days)),
    ("static Duration ofHours(long)", of_unit!(Unit::Hours)),
    ("static Duration ofMillis(long)", of_unit!(Unit::Millis)),
    ("static Duration ofMinutes(long)", of_unit!(Unit::Minutes)),
    ("static Duration ofNanos(long)", of_unit!(Unit::Nanos)),
    ("static Duration ofSeconds(long)", of_unit!(Unit::Seconds)),
    ("static Duration ofSeconds(long,long)", |_, of| {
        let seconds = times(number(of, 0)?, Unit::Seconds)?;
        duration(seconds + i128::from(number(of, 1)?))
    }),
    ("static Duration parse(CharSequence)", |_, of| {
        let length = read::duration(&super::formats::text(of)?)?;
        Ok(kept(Time::Duration(length)))
    }),
    ("Duration plus(Duration)", |_, of| {
        sum(of, length(of, 1)?.whole())
    }),
    ("Duration plus(long,TemporalUnit)", |_, of| {
        sum(of, times(number(of, 1)?, unit(of, 2)?)?)
    }),
    ("Duration plusDays(long)", count!(+ Unit::Days)),
    ("Duration plusHours(long)", count!(+ Unit::Hours)),
    ("Duration plusMillis(long)", count!(+ Unit::Millis)),
    ("Duration plusMinutes(long)", count!(+ Unit::Minutes)),
    ("Duration plusNanos(long)", count!(+ Unit::Nanos)),
    ("Duration plusSeconds(long)", count!(+ Unit::Seconds)),
    ("long toDays()", part!(Unit::Days)),
    ("long toHours()", part!(Unit::Hours)),
    ("long toMinutes()", part!(Unit::Minutes)),
    ("long toMillis()", whole!(Unit::Millis)),
    ("long toNanos()", whole!(Unit::Nanos)),
    ("Duration withNanos(int)", |_, of| {
        let nanos = Field::NanoOfSecond.check(number(of, 1)?)?;
        Ok(kept(Time::Duration(Seconds {
            nanos,
            ..length(of, 0)?
        })))
    }),
    ("Duration withSeconds(long)", |_, of| {
        Ok(kept(Time::Duration(Seconds {
            seconds: number(of, 1)?,
            ..length(of, 0)?
        })))
    }),
];

fn parts(of: &[Value], at: usize) -> Result<[i32; 3], Fault> {
    let Time::Period(parts) = time(of, at)? else {
        let why = "Unit must be Years, Months or Days, but was Seconds";
        return Err(crate::time::invalid(why));
    };
    Ok(*parts)
}

fn period(of: [i64; 3]) -> Done {
    let [years, months, days] = of;
    Ok(kept(Time::Period([
        change::to_int(years)?,
        change::to_int(months)?,
        change::to_int(days)?,
    ])))
}

/// The period with `more` of one of its parts, or with another value there if it is only `set`.
fn with_part(of: &[Value], at: usize, sign: i64, set: bool) -> Done {
    let mut all = parts(of, 0)?.map(i64::from);
    let more = number(of, 1)?.checked_mul(sign).ok_or_else(overflow)?;
    all[at] = if set {
        more
    } else {
        all[at].checked_add(more).ok_or_else(overflow)?
    };
    period(all)
}

fn joined(of: &[Value], sign: i64) -> Done {
    let (one, two) = (parts(of, 0)?, parts(of, 1)?);
    let part = |at: usize| i64::from(one[at]) + sign * i64::from(two[at]);
    period([part(0), part(1), part(2)])
}

fn scaled(of: &[Value], by: i64) -> Done {
    period(parts(of, 0)?.map(|part| i64::from(part) * by))
}

const PERIOD: &[(&str, Native)] = &[
    ("static Period between(LocalDate,LocalDate)", |_, of| {
        let (from, to) = (time(of, 0)?.day(), time(of, 1)?.day());
        let period = until::period(from.ok_or_else(null)?, to.ok_or_else(null)?)?;
        Ok(kept(Time::Period(period)))
    }),
    ("static Period from(TemporalAmount)", |_, of| {
        parts(of, 0).map(|parts| kept(Time::Period(parts)))
    }),
    ("int getDays()", |_, of| Ok(Value::Int(parts(of, 0)?[2]))),
    ("int getMonths()", |_, of| Ok(Value::Int(parts(of, 0)?[1]))),
    ("int getYears()", |_, of| Ok(Value::Int(parts(of, 0)?[0]))),
    ("boolean isNegative()", |_, of| {
        let is_below = parts(of, 0)?.iter().any(|part| *part < 0);
        Ok(Value::Bool(is_below))
    }),
    ("boolean isZero()", |_, of| {
        Ok(Value::Bool(parts(of, 0)? == [0; 3]))
    }),
    ("static Period of(int,int,int)", |_, of| {
        period([number(of, 0)?, number(of, 1)?, number(of, 2)?])
    }),
    ("static Period ofDays(int)", |_, of| {
        period([0, 0, number(of, 0)?])
    }),
    ("static Period ofMonths(int)", |_, of| {
        period([0, number(of, 0)?, 0])
    }),
    ("static Period ofWeeks(int)", |_, of| {
        period([0, 0, number(of, 0)? * 7])
    }),
    ("static Period ofYears(int)", |_, of| {
        period([number(of, 0)?, 0, 0])
    }),
    ("static Period parse(CharSequence)", |_, of| {
        let parts = read::period(&super::formats::text(of)?)?;
        Ok(kept(Time::Period(parts)))
    }),
    ("Period plus(TemporalAmount)", |_, of| joined(of, 1)),
    ("Period plusYears(long)", |_, of| with_part(of, 0, 1, false)),
    ("Period plusMonths(long)", |_, of| {
        with_part(of, 1, 1, false)
    }),
    ("Period plusDays(long)", |_, of| with_part(of, 2, 1, false)),
    ("Period minus(TemporalAmount)", |_, of| joined(of, -1)),
    ("Period minusYears(long)", |_, of| {
        with_part(of, 0, -1, false)
    }),
    ("Period minusMonths(long)", |_, of| {
        with_part(of, 1, -1, false)
    }),
    ("Period minusDays(long)", |_, of| {
        with_part(of, 2, -1, false)
    }),
    ("Period multipliedBy(int)", |_, of| {
        scaled(of, int(of, 1)?.into())
    }),
    ("Period negated()", |_, of| scaled(of, -1)),
    ("Period normalized()", |_, of| {
        let [years, months, days] = parts(of, 0)?.map(i64::from);
        let months = years * 12 + months;
        period([months / 12, months % 12, days])
    }),
    ("long toTotalMonths()", |_, of| {
        let [years, months, _] = parts(of, 0)?.map(i64::from);
        Ok(Value::Long(years * 12 + months))
    }),
    ("Period withYears(int)", |_, of| with_part(of, 0, 1, true)),
    ("Period withMonths(int)", |_, of| with_part(of, 1, 1, true)),
    ("Period withDays(int)", |_, of| with_part(of, 2, 1, true)),
];

pub(in crate::classes) const CLASSES: &[Listed] = &[
    Listed {
        name: "java.time.temporal.TemporalAmount",
        has: &[
            ("Temporal addTo(Temporal)", |run, of| {
                change::plus_amount(run, time(of, 1)?, time(of, 0)?, 1).map(kept)
            }),
            ("long get(TemporalUnit)", |_, of| {
                let unit = unit(of, 1)?;
                let part = match (time(of, 0)?, unit) {
                    (Time::Duration(length), Unit::Seconds) => length.seconds,
                    (Time::Duration(length), Unit::Nanos) => length.nanos,
                    (Time::Period([years, ..]), Unit::Years) => (*years).into(),
                    (Time::Period([_, months, _]), Unit::Months) => (*months).into(),
                    (Time::Period([.., days]), Unit::Days) => (*days).into(),
                    _ => return Err(unsupported("unit", unit.shown())),
                };
                Ok(Value::Long(part))
            }),
            ("List getUnits()", |_, of| {
                let units: &[Unit] = match time(of, 0)? {
                    Time::Duration(_) => &[Unit::Seconds, Unit::Nanos],
                    _ => &[Unit::Years, Unit::Months, Unit::Days],
                };
                let units = units.iter().map(|unit| kept(Time::Unit(*unit)));
                let units: Vec<Value> = units.collect();
                Ok(Value::object(Object::List(ListKind::Fixed, units.into())))
            }),
            ("Temporal subtractFrom(Temporal)", |run, of| {
                change::plus_amount(run, time(of, 1)?, time(of, 0)?, -1).map(kept)
            }),
        ],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.Duration",
        is: &["TemporalAmount", "Comparable"],
        has: DURATION,
        constants: &[("Duration ZERO", || {
            kept(Time::Duration(Seconds {
                seconds: 0,
                nanos: 0,
            }))
        })],
        ..Listed::PLAIN
    },
    Listed {
        name: "java.time.Period",
        is: &["TemporalAmount"],
        has: PERIOD,
        constants: &[("Period ZERO", || kept(Time::Period([0; 3])))],
        ..Listed::PLAIN
    },
];
