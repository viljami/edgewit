//! The routing values that OpenSearch's routing processors give a document, and a search that looks for it: one for the
//! start of a path, one for an access list and one for a stretch of time (ADR 0297).

use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};

use super::config::Config;
use crate::{
    date_format::{self, Fill, civil_from_days, days_from_civil},
    error::IndexError,
    java_time::Parsed,
    murmur::murmur3,
};

const MILLIS_PER_HOUR: i64 = 3_600_000;
const MILLIS_PER_DAY: i64 = 24 * MILLIS_PER_HOUR;

/// The most stretches of time that one range names.
const MOST_BUCKETS: usize = 100;

/// Which of the options that are true or false a processor has, with what they are when they are left out.
type Flags<const N: usize> = [(&'static str, bool); N];

fn flags<const N: usize>(config: &mut Config, of: Flags<N>) -> Result<[bool; N], IndexError> {
    let mut given = [false; N];
    for (slot, (name, default)) in given.iter_mut().zip(of) {
        *slot = config.boolean(name, default)?;
    }
    Ok(given)
}

fn refused(config: &Config, option: &str, why: &str) -> IndexError {
    config.error(Some(option), format!("[{option}] {why}"))
}

/// The error for the text option `name` when `value` is empty.
fn filled(config: &Config, name: &str, value: &str) -> Result<(), IndexError> {
    if value.is_empty() {
        return Err(refused(config, name, "cannot be null or empty"));
    }
    Ok(())
}

/// The first half of the hash of `text`, without its sign.
fn number(text: &str) -> String {
    let hash = murmur3(text.as_bytes()).0.cast_signed();
    // The least number has no positive one.
    hash.checked_abs().unwrap_or_default().to_string()
}

/// The routing of `text`, what a document's access list says.
#[must_use]
pub fn of_acl(text: &str) -> String {
    let (first, second) = murmur3(text.as_bytes());
    URL_SAFE_NO_PAD.encode([first.to_be_bytes(), second.to_be_bytes()].concat())
}

/// How paths are cut to their first segments.
#[derive(Debug)]
pub struct Paths {
    depth: usize,
    separator: String,
}

impl Paths {
    /// Reads `path_field`, `anchor_depth`, `path_separator` and `of`: the field, the flags, and how its paths are cut.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for an option that is missing or not possible.
    pub fn parse<const N: usize>(
        config: &mut Config,
        of: Flags<N>,
    ) -> Result<(String, [bool; N], Self), IndexError> {
        let field = config.string("path_field")?;
        let depth = config.int("anchor_depth", 2)?;
        let separator = config.opt_string("path_separator")?;
        let given = flags(config, of)?;
        let separator = separator.unwrap_or_else(|| "/".to_owned());
        let depth = usize::try_from(depth).unwrap_or_default();
        if depth == 0 {
            return Err(refused(config, "anchor_depth", "must be greater than 0"));
        }
        filled(config, "path_separator", &separator)?;
        filled(config, "path_field", &field)?;
        Ok((field, given, Self { depth, separator }))
    }

    /// The routing of `path`.
    #[must_use]
    pub fn routing(&self, path: &str) -> String {
        number(&self.anchor(path))
    }

    /// The first segments of `path`.
    fn anchor(&self, path: &str) -> String {
        // What Java's `trim` takes off.
        let path = path.trim_matches(|c| c <= ' ');
        let path = path.trim_start_matches(&self.separator);
        let path = path.trim_end_matches(&self.separator);
        let whole = self.collapsed(path);
        let segments: Vec<&str> = whole
            .split(&self.separator)
            .take(self.depth)
            .filter(|segment| !segment.is_empty())
            .collect();
        if segments.is_empty() {
            return "_root".to_owned();
        }
        segments.join(&self.separator)
    }

    /// `path` with one separator for several. As in OpenSearch, only the last character of a separator of several counts
    /// as repeated.
    fn collapsed(&self, path: &str) -> String {
        let last = self.separator.chars().next_back().unwrap_or_default();
        let mut collapsed = String::new();
        let mut rest = path;
        while let Some(at) = rest.find(&self.separator) {
            let (before, after) = rest.split_at(at + self.separator.len());
            collapsed.push_str(before);
            rest = after.trim_start_matches(last);
        }
        collapsed + rest
    }
}

#[derive(Debug, Clone, Copy)]
enum Granularity {
    Hour,
    Day,
    Week,
    Month,
}

/// How moments are put into stretches of time.
#[derive(Debug)]
pub struct Times {
    granularity: Granularity,
    format: String,
    hashed: bool,
}

/// A moment as a text gives it.
#[derive(Debug, Clone, Copy)]
struct Moment {
    /// Milliseconds since 1970 of the text's own clock.
    local: i64,
    /// How far that clock is from UTC.
    offset: i64,
}

impl Times {
    /// Reads `timestamp_field`, `granularity`, `format`, `of` and `hash_bucket`: the field, the flags, and how its times
    /// are put together.
    ///
    /// # Errors
    ///
    /// OpenSearch's `parse_exception` for an option that is missing or not possible.
    pub fn parse<const N: usize>(
        config: &mut Config,
        of: Flags<N>,
    ) -> Result<(String, [bool; N], Self), IndexError> {
        let field = config.string("timestamp_field")?;
        let name = config.string("granularity")?;
        let format = config.opt_string("format")?;
        let given = flags(config, of)?;
        let hashed = config.boolean("hash_bucket", false)?;
        filled(config, "timestamp_field", &field)?;
        filled(config, "granularity", &name)?;
        let granularity = match name.to_uppercase().as_str() {
            "HOUR" => Granularity::Hour,
            "DAY" => Granularity::Day,
            "WEEK" => Granularity::Week,
            "MONTH" => Granularity::Month,
            _ => {
                let why = format!(
                    "Invalid granularity: {name}. Supported values are: hour, day, week, month"
                );
                return Err(refused(config, "granularity", &why));
            }
        };
        let format = format.unwrap_or_else(|| "strict_date_optional_time".to_owned());
        date_format::check_given(&format).map_err(|error| {
            let why = format!("invalid date format: {}", error.reason);
            refused(config, "format", &why)
        })?;
        let times = Self {
            granularity,
            format,
            hashed,
        };
        Ok((field, given, times))
    }

    /// The routing of `text`, a moment.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a text that is no date.
    pub fn routing(&self, text: &str) -> Result<String, IndexError> {
        let moment = self.read(text)?;
        Ok(self.shown(self.granularity.start(moment.local)))
    }

    /// The routings of the documents from the moment `from` to the moment `to`: of the first 100 stretches of time. With one of
    /// them only that of the moment itself, as in OpenSearch.
    ///
    /// # Errors
    ///
    /// Those of [`Times::routing`].
    pub fn between(&self, from: Option<&str>, to: Option<&str>) -> Result<Vec<String>, IndexError> {
        let (from, to) = match (from, to) {
            (Some(from), Some(to)) => (self.read(from)?, self.read(to)?),
            (one, other) => {
                let one = one.or(other).map(|text| self.routing(text));
                return one.into_iter().collect();
            }
        };
        let end = self.granularity.start(to.local) - to.offset;
        let mut at = self.granularity.start(from.local);
        let mut routings = Vec::new();
        while at - from.offset <= end && routings.len() < MOST_BUCKETS {
            routings.push(self.shown(at));
            at = self.granularity.next(at);
        }
        Ok(routings)
    }

    fn read(&self, text: &str) -> Result<Moment, IndexError> {
        let read = date_format::read(&self.format, text, Fill::Start);
        match read.ok_or_else(|| date_format::unreadable(text, &self.format))? {
            Parsed::Offset(millis, offset) => Ok(Moment {
                local: millis + offset,
                offset,
            }),
            Parsed::Instant(local) | Parsed::Local(local) => Ok(Moment { local, offset: 0 }),
        }
    }

    /// The routing of the stretch that starts at `start`.
    fn shown(&self, start: i64) -> String {
        let days = start.div_euclid(MILLIS_PER_DAY);
        let (year, month, day) = civil_from_days(days);
        let name = match self.granularity {
            Granularity::Hour => {
                let hour = start.rem_euclid(MILLIS_PER_DAY) / MILLIS_PER_HOUR;
                format!("{year}-{month:02}-{day:02}T{hour:02}")
            }
            Granularity::Day => format!("{year}-{month:02}-{day:02}"),
            Granularity::Week => {
                // A week is one of the year that its Thursday is in.
                let thursday = days + 3;
                let (year, _, _) = civil_from_days(thursday);
                let week = (thursday - days_from_civil(year, 1, 1)) / 7 + 1;
                format!("{year}-W{week:02}")
            }
            Granularity::Month => format!("{year}-{month:02}"),
        };
        if self.hashed { number(&name) } else { name }
    }
}

impl Granularity {
    /// Where the stretch of time that `at` is in starts.
    fn start(self, at: i64) -> i64 {
        let days = at.div_euclid(MILLIS_PER_DAY);
        match self {
            Self::Hour => at - at.rem_euclid(MILLIS_PER_HOUR),
            Self::Day => days * MILLIS_PER_DAY,
            // 1970 began on a Thursday.
            Self::Week => (days - (days + 3).rem_euclid(7)) * MILLIS_PER_DAY,
            Self::Month => {
                let (year, month, _) = civil_from_days(days);
                days_from_civil(year, month, 1) * MILLIS_PER_DAY
            }
        }
    }

    /// Where the stretch after the one that starts at `start` starts.
    fn next(self, start: i64) -> i64 {
        match self {
            Self::Hour => start + MILLIS_PER_HOUR,
            Self::Day => start + MILLIS_PER_DAY,
            Self::Week => start + 7 * MILLIS_PER_DAY,
            Self::Month => self.start(start + 31 * MILLIS_PER_DAY),
        }
    }
}

#[cfg(test)]
mod tests;
