//! What has a name: days of the week, months, styles of text and languages.

use super::{Time, compared, kept, parents::number, time};
use crate::{
    classes::{Done, Listed, given::truth},
    fault::{Fault, null, thrown},
    run::Run,
    time::{DAYS, Field, MONTHS, STYLES, civil},
    types::Type,
    value::Value,
};

/// The constant among `all` that has the name that a method got.
pub(super) fn constant(of: &[Value], class: &str, mut all: impl Iterator<Item = Time>) -> Done {
    let name = super::formats::text(of)?;
    let found = all.find(|one| one.named().is_some_and(|(own, _)| own == &*name));
    found.map(kept).ok_or_else(|| {
        let why = format!("No enum constant {class}.{name}");
        thrown("IllegalArgumentException", why)
    })
}

/// The constants of a class that has `count` of them.
fn array(class: &str, all: impl Iterator<Item = Time>) -> Value {
    Value::array(Type::class(class), all.map(kept).collect())
}

fn weekdays() -> impl Iterator<Item = Time> {
    (1..).take(DAYS.len()).map(Time::Weekday)
}

fn months() -> impl Iterator<Item = Time> {
    (1..).take(MONTHS.len()).map(Time::Month)
}

fn styles() -> impl Iterator<Item = Time> {
    (0..STYLES.len()).map(Time::Style)
}

/// The number of a day or a month, from 1.
fn numbered(of: &[Value], field: Field) -> Result<i64, Fault> {
    time(of, 0)?.has(field).ok_or_else(null)
}

/// The day or month `by` later than the one at `at`, of `count`.
const fn turned(at: i64, by: i64, count: i64) -> i64 {
    (at - 1 + by % count).rem_euclid(count) + 1
}

/// The refusal of a number that no day or month has.
fn checked(of: &[Value], what: &str, count: i64) -> Result<i64, Fault> {
    let given = number(of, 0)?;
    if (1..=count).contains(&given) {
        return Ok(given);
    }
    Err(crate::time::invalid(format!(
        "Invalid value for {what}: {given}"
    )))
}

/// `getDisplayName`: the languages' names are known where the script runs.
fn shown(run: &mut Run<'_>, of: &[Value]) -> Done {
    let (Time::Style(style), Time::Locale(_)) = (time(of, 1)?, time(of, 2)?) else {
        return Err(null());
    };
    let style = Value::Int(i32::try_from(*style).unwrap_or(0));
    run.help("time.name", &[of[0].clone(), style, of[2].clone()])
}

fn value(of: &[Value], field: Field) -> Done {
    crate::time::change::to_int(numbered(of, field)?).map(Value::Int)
}

fn length(of: &[Value], is_leap: bool) -> Done {
    let days = civil::days_of(numbered(of, Field::MonthOfYear)?, is_leap);
    crate::time::change::to_int(days).map(Value::Int)
}

const ENUM: Listed = Listed {
    name: "java.lang.Enum",
    is: &["Comparable"],
    has: &[
        ("int compareTo(Enum)", compared),
        ("String name()", |_, of| {
            let (name, _) = time(of, 0)?.named().ok_or_else(null)?;
            Ok(Value::text(name))
        }),
        ("int ordinal()", |_, of| {
            let (_, place) = time(of, 0)?.named().ok_or_else(null)?;
            crate::time::change::to_int(place).map(Value::Int)
        }),
    ],
    ..Listed::PLAIN
};

const WEEKDAY: Listed = Listed {
    name: "java.time.DayOfWeek",
    is: &["Enum", "TemporalAccessor", "TemporalAdjuster"],
    has: &[
        ("static DayOfWeek from(TemporalAccessor)", |_, of| {
            let day = time(of, 0)?.has(Field::DayOfWeek);
            let day = day.ok_or_else(|| super::dates::lacks(&of[0], "DayOfWeek"))?;
            Ok(kept(Time::Weekday(day)))
        }),
        ("String getDisplayName(TextStyle,Locale)", shown),
        ("int getValue()", |_, of| value(of, Field::DayOfWeek)),
        ("DayOfWeek minus(long)", |_, of| {
            turn(of, Field::DayOfWeek, -1)
        }),
        ("static DayOfWeek of(int)", |_, of| {
            checked(of, "DayOfWeek", 7).map(|day| kept(Time::Weekday(day)))
        }),
        ("DayOfWeek plus(long)", |_, of| {
            turn(of, Field::DayOfWeek, 1)
        }),
        ("static DayOfWeek valueOf(String)", |_, of| {
            constant(of, "java.time.DayOfWeek", weekdays())
        }),
        ("static DayOfWeek[] values()", |_, _| {
            Ok(array("DayOfWeek", weekdays()))
        }),
    ],
    constants: &[
        ("DayOfWeek MONDAY", || kept(Time::Weekday(1))),
        ("DayOfWeek TUESDAY", || kept(Time::Weekday(2))),
        ("DayOfWeek WEDNESDAY", || kept(Time::Weekday(3))),
        ("DayOfWeek THURSDAY", || kept(Time::Weekday(4))),
        ("DayOfWeek FRIDAY", || kept(Time::Weekday(5))),
        ("DayOfWeek SATURDAY", || kept(Time::Weekday(6))),
        ("DayOfWeek SUNDAY", || kept(Time::Weekday(7))),
    ],
    ..Listed::PLAIN
};

fn turn(of: &[Value], field: Field, sign: i64) -> Done {
    let at = numbered(of, field)?;
    let by = |count: i64| number(of, 1).map(|by| turned(at, by % count * sign, count));
    Ok(kept(if field == Field::DayOfWeek {
        Time::Weekday(by(7)?)
    } else {
        Time::Month(by(12)?)
    }))
}

const MONTH: Listed = Listed {
    name: "java.time.Month",
    is: &["Enum", "TemporalAccessor", "TemporalAdjuster"],
    has: &[
        ("int firstDayOfYear(boolean)", |_, of| {
            let day = civil::first_day(numbered(of, Field::MonthOfYear)?, truth(of, 1)?);
            crate::time::change::to_int(day).map(Value::Int)
        }),
        ("Month firstMonthOfQuarter()", |_, of| {
            let month = numbered(of, Field::MonthOfYear)?;
            Ok(kept(Time::Month((month - 1) / 3 * 3 + 1)))
        }),
        ("static Month from(TemporalAccessor)", |_, of| {
            let month = time(of, 0)?.has(Field::MonthOfYear);
            let month = month.ok_or_else(|| super::dates::lacks(&of[0], "Month"))?;
            Ok(kept(Time::Month(month)))
        }),
        ("String getDisplayName(TextStyle,Locale)", shown),
        ("int getValue()", |_, of| value(of, Field::MonthOfYear)),
        ("int length(boolean)", |_, of| length(of, truth(of, 1)?)),
        ("int maxLength()", |_, of| length(of, true)),
        ("int minLength()", |_, of| length(of, false)),
        ("Month minus(long)", |_, of| {
            turn(of, Field::MonthOfYear, -1)
        }),
        ("static Month of(int)", |_, of| {
            checked(of, "MonthOfYear", 12).map(|month| kept(Time::Month(month)))
        }),
        ("Month plus(long)", |_, of| turn(of, Field::MonthOfYear, 1)),
        ("static Month valueOf(String)", |_, of| {
            constant(of, "java.time.Month", months())
        }),
        ("static Month[] values()", |_, _| {
            Ok(array("Month", months()))
        }),
    ],
    constants: &[
        ("Month JANUARY", || kept(Time::Month(1))),
        ("Month FEBRUARY", || kept(Time::Month(2))),
        ("Month MARCH", || kept(Time::Month(3))),
        ("Month APRIL", || kept(Time::Month(4))),
        ("Month MAY", || kept(Time::Month(5))),
        ("Month JUNE", || kept(Time::Month(6))),
        ("Month JULY", || kept(Time::Month(7))),
        ("Month AUGUST", || kept(Time::Month(8))),
        ("Month SEPTEMBER", || kept(Time::Month(9))),
        ("Month OCTOBER", || kept(Time::Month(10))),
        ("Month NOVEMBER", || kept(Time::Month(11))),
        ("Month DECEMBER", || kept(Time::Month(12))),
    ],
    ..Listed::PLAIN
};

fn style(of: &[Value]) -> Result<usize, Fault> {
    match time(of, 0)? {
        Time::Style(style) => Ok(*style),
        _ => Err(null()),
    }
}

const STYLE: Listed = Listed {
    name: "java.time.format.TextStyle",
    is: &["Enum"],
    has: &[
        ("TextStyle asNormal()", |_, of| {
            Ok(kept(Time::Style(style(of)? & !1)))
        }),
        ("TextStyle asStandalone()", |_, of| {
            Ok(kept(Time::Style(style(of)? | 1)))
        }),
        ("boolean isStandalone()", |_, of| {
            Ok(Value::Bool(style(of)? & 1 == 1))
        }),
        ("static TextStyle valueOf(String)", |_, of| {
            constant(of, "java.time.format.TextStyle", styles())
        }),
        ("static TextStyle[] values()", |_, _| {
            Ok(array("TextStyle", styles()))
        }),
    ],
    constants: &[
        ("TextStyle FULL", || kept(Time::Style(0))),
        ("TextStyle FULL_STANDALONE", || kept(Time::Style(1))),
        ("TextStyle SHORT", || kept(Time::Style(2))),
        ("TextStyle SHORT_STANDALONE", || kept(Time::Style(3))),
        ("TextStyle NARROW", || kept(Time::Style(4))),
        ("TextStyle NARROW_STANDALONE", || kept(Time::Style(5))),
    ],
    ..Listed::PLAIN
};

fn language(tag: &str) -> Value {
    kept(Time::Locale(tag.into()))
}

fn tag(of: &[Value]) -> Result<&str, Fault> {
    match time(of, 0)? {
        Time::Locale(tag) => Ok(tag),
        _ => Err(null()),
    }
}

/// `new Locale(language, country)`
fn made(_: &mut Run<'_>, of: &[Value]) -> Done {
    let language_part = super::formats::text(of)?.to_lowercase();
    let Some(country) = of.get(1) else {
        return Ok(language(&language_part));
    };
    let country = crate::value::show(country).to_uppercase();
    let tag = format!("{language_part}-{country}");
    Ok(language(tag.trim_end_matches('-')))
}

/// The country in a language's tag: `fi-FI`.
fn country(tag: &str) -> &str {
    let is_country =
        |part: &&str| part.len() == 2 && part.bytes().all(|of| of.is_ascii_uppercase());
    tag.split('-').skip(1).find(is_country).unwrap_or("")
}

const LOCALE: Listed = Listed {
    name: "java.util.Locale",
    makes: &[("(String)", made), ("(String,String)", made)],
    has: &[
        ("static Locale forLanguageTag(String)", |_, of| {
            let given = super::formats::text(of)?;
            let mut parts = given.split(['-', '_']);
            let first = parts.next().unwrap_or("").to_lowercase();
            let rest = parts.map(|part| match part.len() {
                2 => part.to_uppercase(),
                _ => part.to_owned(),
            });
            let whole: Vec<String> = std::iter::once(first).chain(rest).collect();
            Ok(language(&whole.join("-")))
        }),
        ("String getCountry()", |_, of| {
            Ok(Value::text(country(tag(of)?)))
        }),
        ("String getLanguage()", |_, of| {
            let first = tag(of)?.split('-').next();
            Ok(Value::text(first.unwrap_or("")))
        }),
        ("String toLanguageTag()", |_, of| {
            let tag = tag(of)?;
            Ok(Value::text(if tag.is_empty() { "und" } else { tag }))
        }),
    ],
    constants: &[
        ("Locale CANADA", || language("en-CA")),
        ("Locale CANADA_FRENCH", || language("fr-CA")),
        ("Locale CHINA", || language("zh-CN")),
        ("Locale CHINESE", || language("zh")),
        ("Locale ENGLISH", || language("en")),
        ("Locale FRANCE", || language("fr-FR")),
        ("Locale FRENCH", || language("fr")),
        ("Locale GERMAN", || language("de")),
        ("Locale GERMANY", || language("de-DE")),
        ("Locale ITALIAN", || language("it")),
        ("Locale ITALY", || language("it-IT")),
        ("Locale JAPAN", || language("ja-JP")),
        ("Locale JAPANESE", || language("ja")),
        ("Locale KOREA", || language("ko-KR")),
        ("Locale KOREAN", || language("ko")),
        ("Locale PRC", || language("zh-CN")),
        ("Locale ROOT", || language("")),
        ("Locale SIMPLIFIED_CHINESE", || language("zh-CN")),
        ("Locale TAIWAN", || language("zh-TW")),
        ("Locale TRADITIONAL_CHINESE", || language("zh-TW")),
        ("Locale UK", || language("en-GB")),
        ("Locale US", || language("en-US")),
    ],
    ..Listed::PLAIN
};

pub(in crate::classes) const CLASSES: &[Listed] = &[ENUM, WEEKDAY, MONTH, STYLE, LOCALE];
