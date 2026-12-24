//! The date and time functions.
//! <https://docs.opensearch.org/3.10/search-plugins/sql/functions/#date-and-time>

use jiff::{
    SignedDuration,
    civil::{Date, DateTime, Time},
    tz::TimeZone,
};

use super::{
    Unit, date_text,
    eval::{Bad, Context},
    moment::{self, day_number, day_numbered, epoch_seconds, numbered, zone},
    signature::{Function, Gives},
    value::Val,
    weeks,
};

mod parts;
pub mod sums;

const DAY: &str = "{[DATE],[TIMESTAMP],[STRING]}";
const ANY: &str = "{[TIME],[DATE],[TIMESTAMP],[STRING]}";
const CLOCK: &str = "{[STRING],[TIME],[DATE],[TIMESTAMP]}";
const WEEK: &str = "{[TIME],[DATE],[TIMESTAMP],[STRING],[TIME,INTEGER],[DATE,INTEGER],[TIMESTAMP,INTEGER],\
                    [STRING,INTEGER]}";
const TEXT: &str = "{[STRING,STRING],[DATE,STRING],[TIME,STRING],[TIMESTAMP,STRING]}";
const PART: &str = "{[STRING,DATE],[STRING,TIME],[STRING,TIMESTAMP],[STRING,STRING]}";
const ZONES: &str = "{[TIMESTAMP,STRING,STRING],[STRING,STRING,STRING]}";

/// A function of a day, as a whole number.
macro_rules! of_date {
    ($names:expr, $takes:expr, $of:expr) => {
        Function::new($names, $takes, Gives::Integer, |context, args| {
            let of: fn(Date) -> i64 = $of;
            Ok(of(context.date(&args[0])?).into())
        })
    };
}

/// A function of a time of day, as a whole number.
macro_rules! of_time {
    ($names:expr, $takes:expr, $gives:expr, $of:expr) => {
        Function::new($names, $takes, $gives, |_, args| {
            let of: fn(Time) -> i64 = $of;
            Ok(of(clock(&args[0])?).into())
        })
    };
}

pub const FUNCTIONS: &[Function] = &[
    of_date!(&["year"], DAY, |date| i64::from(date.year())),
    of_date!(&["quarter"], DAY, |date| (i64::from(date.month()) + 2) / 3),
    of_date!(&["month", "month_of_year"], ANY, |date| i64::from(
        date.month()
    )),
    of_date!(&["day"], DAY, |date| i64::from(date.day())),
    of_date!(&["dayofmonth", "day_of_month"], ANY, |date| i64::from(
        date.day()
    )),
    of_date!(&["dayofweek", "day_of_week"], ANY, weeks::day_of_week),
    of_date!(&["weekday"], ANY, |date| (weeks::day_of_week(date) + 5) % 7),
    of_date!(&["dayofyear", "day_of_year"], ANY, |date| i64::from(
        date.day_of_year()
    )),
    Function::new(
        &["week", "week_of_year", "weekofyear"],
        WEEK,
        Gives::Integer,
        |context, args| Ok(weeks::week(context.date(&args[0])?, mode(args))?.into()),
    ),
    Function::new(&["yearweek"], WEEK, Gives::Integer, |context, args| {
        Ok(weeks::year_week(context.date(&args[0])?, mode(args))?.into())
    }),
    of_time!(&["hour", "hour_of_day"], CLOCK, Gives::Integer, |time| {
        i64::from(time.hour())
    }),
    of_time!(
        &["minute", "minute_of_hour"],
        CLOCK,
        Gives::Integer,
        |time| i64::from(time.minute())
    ),
    of_time!(&["minute_of_day"], CLOCK, Gives::Integer, |time| seconds(
        time
    ) / 60),
    of_time!(
        &["second", "second_of_minute"],
        CLOCK,
        Gives::Integer,
        |time| i64::from(time.second())
    ),
    of_time!(
        &["microsecond"],
        "{[STRING],[TIME],[TIMESTAMP]}",
        Gives::Integer,
        micros
    ),
    of_time!(
        &["time_to_sec"],
        "{[STRING],[TIME],[TIMESTAMP]}",
        Gives::Long,
        seconds
    ),
    Function::new(&["dayname"], DAY, Gives::Text, |context, args| {
        Ok(weeks::day_name(context.date(&args[0])?).into())
    }),
    Function::new(&["monthname"], DAY, Gives::Text, |context, args| {
        Ok(weeks::month_name(context.date(&args[0])?).into())
    }),
    Function::new(
        &["date"],
        "{[STRING],[DATE],[TIMESTAMP]}",
        Gives::Date,
        |context, args| Ok(context.date(&args[0])?.into()),
    ),
    Function::new(
        &["time"],
        "{[STRING],[DATE],[TIME],[TIMESTAMP]}",
        Gives::Time,
        |_, args| Ok(Context::time(&args[0])?.into()),
    ),
    Function::new(
        &["timestamp"],
        "{[TIMESTAMP],[TIMESTAMP,TIMESTAMP]}",
        Gives::Timestamp,
        |context, args| {
            let stamp = context.stamp(&args[0])?;
            Ok(match args.get(1) {
                Some(more) => stamp.checked_add(of_day(Context::time(more)?)).ok().into(),
                None => stamp.into(),
            })
        },
    ),
    Function::new(
        &["datetime"],
        "{[STRING,STRING],[STRING]}",
        Gives::Timestamp,
        |_, args| Ok(datetime(&args[0].text(), args.get(1).map(Val::text).as_deref()).into()),
    ),
    Function::new(&["last_day"], CLOCK, Gives::Date, |context, args| {
        Ok(context.date(&args[0])?.last_of_month().into())
    }),
    Function::new(
        &["to_days"],
        "{[STRING],[TIMESTAMP],[DATE]}",
        Gives::Long,
        |context, args| Ok(day_number(context.date(&args[0])?).into()),
    ),
    Function::new(&["from_days"], "{[LONG]}", Gives::Date, |_, args| {
        Ok(args[0].whole().and_then(day_numbered).into())
    }),
    Function::new(
        &["to_seconds"],
        "{[TIMESTAMP],[LONG]}",
        Gives::Long,
        |context, args| {
            let stamp = match args[0].whole() {
                Some(number) => numbered(number),
                None => Some(context.stamp(&args[0])?),
            };
            Ok(stamp
                .map(|stamp| day_number(stamp.date()) * 86_400 + seconds(stamp.time()))
                .into())
        },
    ),
    Function::new(
        &["unix_timestamp"],
        "{[],[TIMESTAMP],[DATE],[DOUBLE]}",
        Gives::Epoch,
        unix_timestamp,
    ),
    Function::new(
        &["from_unixtime"],
        "{[DOUBLE],[DOUBLE,STRING]}",
        Gives::FromEpoch,
        |_, args| {
            let stamp = args[0].number().and_then(of_epoch);
            Ok(match args.get(1) {
                Some(pattern) => stamp
                    .map(|stamp| date_text::format(stamp, &pattern.text()))
                    .into(),
                None => stamp.into(),
            })
        },
    ),
    Function::new(
        &["sec_to_time"],
        "{[INTEGER],[LONG],[DOUBLE],[FLOAT]}",
        Gives::Time,
        |_, args| {
            Ok(args[0]
                .number()
                .map(|number| wrapped(SignedDuration::from_secs_f64(number)))
                .into())
        },
    ),
    Function::new(
        &["makedate"],
        "{[DOUBLE,DOUBLE]}",
        Gives::Date,
        |_, args| {
            let (year, day) = (rounded(&args[0]), rounded(&args[1]));
            if year < 0 || day <= 0 {
                return Ok(Val::Null);
            }
            let year = i16::try_from(if year == 0 { 2000 } else { year }).ok();
            let first = year.and_then(|year| Date::new(year, 1, 1).ok());
            Ok(first
                .and_then(|first| day_numbered(day_number(first) + day - 1))
                .into())
        },
    ),
    Function::new(
        &["maketime"],
        "{[DOUBLE,DOUBLE,DOUBLE]}",
        Gives::Time,
        |_, args| {
            let part = |at: usize| {
                i8::try_from(rounded(&args[at]))
                    .ok()
                    .filter(|part| *part >= 0)
            };
            let second = args[2]
                .number()
                .filter(|second| (0.0..60.0).contains(second));
            let (Some(hour), Some(minute), Some(second)) = (part(0), part(1), second) else {
                return Ok(Val::Null);
            };
            let start = Time::new(hour, minute, 0, 0).ok();
            Ok(start
                .map(|start| start.wrapping_add(SignedDuration::from_secs_f64(second)))
                .into())
        },
    ),
    Function::new(
        &["period_add"],
        "{[INTEGER,INTEGER]}",
        Gives::Integer,
        |_, args| {
            let more = args[1].whole().unwrap_or_default();
            let months = period(&args[0]).and_then(|months| months.checked_add(more));
            Ok(months
                .filter(|months| *months > 0)
                .map(|months| months / 12 * 100 + months % 12 + 1)
                .into())
        },
    ),
    Function::new(
        &["period_diff"],
        "{[INTEGER,INTEGER]}",
        Gives::Integer,
        |_, args| {
            Ok(period(&args[0])
                .zip(period(&args[1]))
                .map(|(left, right)| left - right)
                .into())
        },
    ),
    Function::new(&["date_format"], TEXT, Gives::Text, |context, args| {
        Ok(date_text::format(context.stamp(&args[0])?, &args[1].text()).into())
    }),
    Function::new(&["time_format"], TEXT, Gives::Text, |_, args| {
        Ok(date_text::format_time(clock(&args[0])?, &args[1].text()).into())
    }),
    Function::new(
        &["str_to_date"],
        "{[STRING,STRING]}",
        Gives::Timestamp,
        |_, args| Ok(date_text::parse(&args[0].text(), &args[1].text()).into()),
    ),
    Function::new(
        &["get_format"],
        "{[STRING,STRING]}",
        Gives::Text,
        |_, args| Ok(date_text::known(&args[0].text(), &args[1].text()).into()),
    ),
    Function::new(&["convert_tz"], ZONES, Gives::Timestamp, |context, args| {
        let stamp = context.stamp(&args[0])?;
        let zones = zone(&args[1].text()).zip(zone(&args[2].text()));
        Ok(zones.and_then(|(from, to)| moved(stamp, &from, &to)).into())
    }),
    Function::new(&["extract"], PART, Gives::Long, |context, args| {
        let part = args[0].text();
        parts::extract(&part, context.stamp(&args[1])?)
            .map(Val::from)
            .ok_or_else(|| parts::unknown(&part))
    }),
    Function::new(
        &[
            "now",
            "current_timestamp",
            "localtimestamp",
            "localtime",
            "utc_timestamp",
        ],
        "{[]}",
        Gives::Timestamp,
        |context, _| Ok(precise(context.now, 0).into()),
    ),
    Function::new(
        &["sysdate"],
        "{[],[INTEGER]}",
        Gives::Timestamp,
        |context, args| {
            Ok(precise(
                context.now,
                args.first().and_then(Val::whole).unwrap_or_default(),
            )
            .into())
        },
    ),
    Function::new(
        &["curdate", "current_date", "utc_date"],
        "{[]}",
        Gives::Date,
        |context, _| Ok(context.now.date().into()),
    ),
    Function::new(
        &["curtime", "current_time", "utc_time"],
        "{[]}",
        Gives::Time,
        |context, _| Ok(precise(context.now, 0).time().into()),
    ),
];

/// The time of day a function reads: of text, `yyyy-MM-dd` alone too.
fn clock(value: &Val) -> Result<Time, Bad> {
    match value {
        Val::Text(text) => moment::time(text).or_else(|bad| match moment::date(text) {
            Ok(_) => Ok(Time::midnight()),
            Err(_) => Err(bad),
        }),
        other => Context::time(other),
    }
}

/// The mode of `WEEK(date, mode)`, 0 without one.
fn mode(args: &[Val]) -> i64 {
    args.get(1).and_then(Val::whole).unwrap_or_default()
}

fn rounded(value: &Val) -> i64 {
    value.number().map_or(0, |number| {
        num_traits::AsPrimitive::<i64>::as_(number.round())
    })
}

/// How long after midnight `time` is.
fn of_day(time: Time) -> SignedDuration {
    Time::midnight().duration_until(time)
}

fn seconds(time: Time) -> i64 {
    of_day(time).as_secs()
}

fn micros(time: Time) -> i64 {
    i64::from(time.subsec_nanosecond() / 1000)
}

/// The time of day `length` after midnight, past midnight as often as it takes.
fn wrapped(length: SignedDuration) -> Time {
    Time::midnight().wrapping_add(length)
}

/// `stamp` with `digits` digits of its fraction, at most 6.
fn precise(stamp: DateTime, digits: i64) -> DateTime {
    let kept = 10_i32.pow(9 - u32::try_from(digits.clamp(0, 6)).unwrap_or_default());
    let nanos = stamp.subsec_nanosecond() / kept * kept;
    stamp
        .with()
        .subsec_nanosecond(nanos)
        .build()
        .unwrap_or(stamp)
}

/// The time `stamp` in the zone `from` is in the zone `to`.
fn moved(stamp: DateTime, from: &TimeZone, to: &TimeZone) -> Option<DateTime> {
    let at = from.to_ambiguous_timestamp(stamp).compatible().ok()?;
    Some(to.to_datetime(at))
}

/// `DATETIME(text[, zone])`: text of a date and a time, with an offset or not, in the zone given.
fn datetime(text: &str, target: Option<&str>) -> Option<DateTime> {
    let (date, clock) = text.split_once(' ')?;
    let sign = clock.find(['+', '-']);
    let (clock, offset) = clock.split_at(sign.unwrap_or(clock.len()));
    let stamp = moment::stamp(&format!("{date} {clock}")).ok()?;
    match target {
        None => Some(stamp),
        Some(target) => moved(
            stamp,
            &zone(if offset.is_empty() { "Z" } else { offset })?,
            &zone(target)?,
        ),
    }
}

fn unix_timestamp(context: &Context, args: &[Val]) -> Result<Val, Bad> {
    let Some(value) = args.first() else {
        return Ok(Val::Real(epoch_seconds(context.now)).whole().into());
    };
    let Some(number) = value.number() else {
        let seconds = epoch_seconds(context.stamp(value)?);
        return Ok(Val::Real(seconds.max(0.0)));
    };
    let stamp = value.whole().and_then(numbered);
    Ok(stamp
        .map(epoch_seconds)
        .map_or(Val::Null, |seconds| Val::Real(seconds + number.fract())))
}

/// The time `seconds` after 1970, for one from 1970 to the year 3000, as the plugin takes them.
fn of_epoch(seconds: f64) -> Option<DateTime> {
    (0.0..32_536_771_200.0).contains(&seconds).then_some(())?;
    // A fraction is read to the microsecond, as far as a `double` of these sizes holds it.
    let micros = num_traits::AsPrimitive::<i64>::as_((seconds * 1e6).round());
    Unit::Microsecond.after(
        Date::constant(1970, 1, 1).to_datetime(Time::midnight()),
        micros,
    )
}

/// The months a period `[yy]yyMM` counts from the year 0, or `None` for one that is no month.
fn period(value: &Val) -> Option<i64> {
    let period = value.whole()?;
    let (year, month) = (period / 100, period % 100);
    let year = match year {
        0..=69 => year + 2000,
        70..=99 => year + 1900,
        year => year,
    };
    (period > 0 && (1..=12).contains(&month)).then_some(year * 12 + month - 1)
}

#[cfg(test)]
mod tests;
