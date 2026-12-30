//! The numbers that a formula can ask of a field: its values and what sums them up, and the parts of dates and places.
//! <https://docs.opensearch.org/3.10/api-reference/script-apis/index/>

use edgewit_expression::variable::Part;
use jiff::{Timestamp, civil::DateTime, tz::TimeZone};
use num_traits::AsPrimitive;

/// How a number comes of the values of a field, of which there are none less than the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Read {
    First,
    Last,
    Sum,
    Mean,
    Median,
    Count,
    IsEmpty,
    /// Of the first moment.
    Date(Unit),
    Latitude,
    Longitude,
    /// 1 if there is a place: OpenSearch has it the wrong way round.
    HasPlace,
}

/// A part of a moment in UTC.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Unit {
    Era,
    CenturyOfEra,
    YearOfEra,
    YearOfCentury,
    Year,
    WeekYear,
    Week,
    /// From 0, as Java's `Calendar` counts.
    MonthFromZero,
    Month,
    DayOfYear,
    DayOfMonth,
    DayOfWeek,
    Hour,
    MinuteOfDay,
    Minute,
    SecondOfDay,
    Second,
    MillisOfDay,
    Millis,
}

/// `year` for `getYear`.
fn getter(name: &str) -> Option<String> {
    let name = name.strip_prefix("get")?;
    let first = name.chars().next().filter(char::is_ascii_uppercase)?;
    Some(format!("{}{}", first.to_ascii_lowercase(), &name[1..]))
}

/// What `member` reads of a field of numbers.
pub(super) fn of_number(member: &Part) -> Option<Read> {
    Some(match member {
        Part::Member(name) => match name.as_str() {
            "value" => Read::First,
            "empty" => Read::IsEmpty,
            "length" => Read::Count,
            _ => return None,
        },
        Part::Method(name) => match name.as_str() {
            "getValue" | "min" => Read::First,
            "max" => Read::Last,
            "avg" => Read::Mean,
            "median" => Read::Median,
            "sum" => Read::Sum,
            "isEmpty" => Read::IsEmpty,
            "size" | "count" => Read::Count,
            _ => return None,
        },
        Part::Key(_) | Part::Index(_) => return None,
    })
}

/// What `member` reads of a field of dates.
pub(super) fn of_date(member: &Part) -> Option<Read> {
    let unit = match member {
        Part::Method(name) => match name.as_str() {
            "getYear" => Some(Unit::Year),
            "getMonth" => Some(Unit::MonthFromZero),
            "getDayOfMonth" => Some(Unit::DayOfMonth),
            "getHourOfDay" => Some(Unit::Hour),
            "getMinutes" => Some(Unit::Minute),
            "getSeconds" => Some(Unit::Second),
            _ => None,
        },
        _ => None,
    };
    unit.map(Read::Date).or_else(|| of_number(member))
}

/// What `member` reads of the `date` of a field of dates.
pub(super) fn of_date_object(member: &Part) -> Option<Read> {
    let name = match member {
        Part::Member(name) => name.clone(),
        Part::Method(name) => getter(name)?,
        Part::Key(_) | Part::Index(_) => return None,
    };
    Some(Read::Date(match name.as_str() {
        "era" => Unit::Era,
        "centuryOfEra" => Unit::CenturyOfEra,
        "yearOfEra" => Unit::YearOfEra,
        "yearOfCentury" => Unit::YearOfCentury,
        "year" => Unit::Year,
        "weekyear" => Unit::WeekYear,
        "weekOfWeekyear" => Unit::Week,
        "monthOfYear" => Unit::Month,
        "dayOfYear" => Unit::DayOfYear,
        "dayOfMonth" => Unit::DayOfMonth,
        "dayOfWeek" => Unit::DayOfWeek,
        "hourOfDay" => Unit::Hour,
        "minuteOfDay" => Unit::MinuteOfDay,
        "minuteOfHour" => Unit::Minute,
        "secondOfDay" => Unit::SecondOfDay,
        "secondOfMinute" => Unit::Second,
        "millisOfDay" => Unit::MillisOfDay,
        "millisOfSecond" => Unit::Millis,
        _ => return None,
    }))
}

/// What `member` reads of a field of places.
pub(super) fn of_place(member: &Part) -> Option<Read> {
    let (Part::Member(name) | Part::Method(name)) = member else {
        return None;
    };
    let is_method = matches!(member, Part::Method(_));
    Some(match (name.as_str(), is_method) {
        ("lat", false) | ("getLat", true) => Read::Latitude,
        ("lon", false) | ("getLon", true) => Read::Longitude,
        ("empty", false) | ("isEmpty", true) => Read::HasPlace,
        _ => return None,
    })
}

impl Read {
    /// The number that comes of `values`, which are in order.
    pub(super) fn of(self, values: &[f64]) -> f64 {
        let (Some(first), Some(last)) = (values.first(), values.last()) else {
            return f64::from(u8::from(self == Self::IsEmpty));
        };
        let count: f64 = values.len().as_();
        let sum = || values.iter().sum::<f64>();
        match self {
            Self::First => *first,
            Self::Last => *last,
            Self::Sum => sum(),
            Self::Mean => sum() / count,
            Self::Median => {
                let half = values.len() / 2;
                if values.len().is_multiple_of(2) {
                    f64::midpoint(values[half - 1], values[half])
                } else {
                    values[half]
                }
            }
            Self::Count => count,
            Self::Date(unit) => unit.of(first.as_()),
            Self::IsEmpty | Self::Latitude | Self::Longitude | Self::HasPlace => 0.0,
        }
    }

    /// The number that comes of the first place of a document.
    pub(super) fn of_place(self, place: Option<(f64, f64)>) -> f64 {
        match (self, place) {
            (Self::Latitude, Some((latitude, _))) => latitude,
            (Self::Longitude, Some((_, longitude))) => longitude,
            (Self::HasPlace, Some(_)) => 1.0,
            _ => 0.0,
        }
    }

    /// Whether it reads places.
    pub(super) fn is_of_places(self) -> bool {
        matches!(self, Self::Latitude | Self::Longitude | Self::HasPlace)
    }
}

impl Unit {
    /// The part of the moment `millis` after 1970; 0 more than 9999 years away.
    fn of(self, millis: i64) -> f64 {
        let at = Timestamp::from_millisecond(millis);
        at.map_or(0.0, |at| self.of_day(TimeZone::UTC.to_datetime(at)))
    }

    fn of_day(self, at: DateTime) -> f64 {
        let year = i32::from(at.year());
        let of_era = if year > 0 { year } else { 1 - year };
        let minutes = i32::from(at.hour()) * 60 + i32::from(at.minute());
        let seconds = minutes * 60 + i32::from(at.second());
        f64::from(match self {
            Self::Era => i32::from(year > 0),
            Self::CenturyOfEra => of_era / 100,
            Self::YearOfEra => of_era,
            Self::YearOfCentury => of_era % 100,
            Self::Year => year,
            Self::WeekYear => i32::from(at.date().iso_week_date().year()),
            Self::Week => i32::from(at.date().iso_week_date().week()),
            Self::MonthFromZero => i32::from(at.month()) - 1,
            Self::Month => i32::from(at.month()),
            Self::DayOfYear => i32::from(at.day_of_year()),
            Self::DayOfMonth => i32::from(at.day()),
            Self::DayOfWeek => i32::from(at.weekday().to_monday_one_offset()),
            Self::Hour => i32::from(at.hour()),
            Self::MinuteOfDay => minutes,
            Self::Minute => i32::from(at.minute()),
            Self::SecondOfDay => seconds,
            Self::Second => i32::from(at.second()),
            Self::MillisOfDay => seconds * 1000 + i32::from(at.millisecond()),
            Self::Millis => i32::from(at.millisecond()),
        })
    }
}

#[cfg(test)]
mod tests;
