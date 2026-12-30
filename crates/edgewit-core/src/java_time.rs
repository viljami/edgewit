//! Java `DateTimeFormatter` patterns, as OpenSearch reads and writes dates with them: in a date field's `format`, a
//! query's or aggregation's `format`, and the ingest `date` and `date_index_name` processors.
//!
//! Letters: `G` (era), `u` and `y` (year, and year of the era; `yy` is 2000–2099), `Q` and `q` (quarter), `M` and `L`
//! (month), `d`, `D` (day of the year), `g` (modified Julian day), `E`, `e` and `c` (weekday), `F` (which such weekday
//! of the month), `Y`, `w` and `W` (a week's year, and its number in the year and the month), `a`, `H`, `h`, `k` and `K`
//! (hours), `m`, `s`, `S` (fraction), `A`, `n` and `N` (milliseconds of the day, nanoseconds of the second and the day),
//! `Z`, `X`, `x` and `O` (offsets), `VV` and `z` (zones), `p` (padding), quoted text and `[optional]` sections. A single
//! letter reads a number of any width and a doubled one exactly two digits, as Java does; a run of digits shared by
//! adjacent numbers leaves the fixed-width ones theirs (`yyyyMMdd`). `B`, `v` and `zzzz` are not read.
//!
//! The names of months, weekdays and day halves, which must match their case, and the first day of a week are those of
//! a [`Locale`]. OpenSearch uses the root unless a date field or an ingest processor names another.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/time/format/DateTimeFormatter.html>

mod fields;
mod letters;
mod locale;
mod offset;
mod parts;
mod read;
mod resolve;
mod write;
mod zone_name;

pub use locale::{Locale, language_tag, tag};
pub(crate) use parts::{Has, Lacks, Parts, Unread};
pub(crate) use read::Read;
pub(crate) use write::iso;

/// The epoch milliseconds of an ISO 8601 `text` with a time and an offset, such as `2026-01-02T03:04:05.678Z`.
#[must_use]
pub fn zoned(text: &str) -> Option<i64> {
    let time = text
        .contains('T')
        .then(|| text.parse::<jiff::Timestamp>().ok())?;
    time.map(jiff::Timestamp::as_millisecond)
}

/// The most digits of a number of any width, as in Java.
const MOST_DIGITS: usize = 19;

/// One piece of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Item {
    Number(Number),
    /// `yy`: the last two digits of a year from 2000 on, of the letter `y` or `u`, or `x` for a week's year.
    ShortYear(char),
    /// The digits after the point, from `least` to `most` of them.
    Fraction {
        least: usize,
        most: usize,
    },
    /// The name of an era (`G`), a quarter (`Q`, `q`), a month (`M`, `L`) or a weekday (`E`, `c`), as this many letters
    /// ask it.
    Name(char, usize),
    /// `AM` or `PM`.
    Half,
    /// An offset as `Z`, `X`, `x` or `O` write it, this many times.
    Offset(char, usize),
    /// A zone by its id, such as `Europe/Helsinki`.
    ZoneId,
    /// A zone by its id or its short name, such as `EST`.
    ZoneName,
    /// The next piece, with spaces before it up to this width.
    Padded(usize, Box<Item>),
    /// A zone at the end of a built-in format.
    Zone(ZoneForm),
    Text(String),
    /// From here on, the case of texts and zones does not matter.
    AnyCase,
    /// A `[section]` that is read when it matches and always written.
    Optional(Vec<Item>),
}

/// A number from `least` to `most` digits wide. `field` is the letter of what it counts, as [`fields::Fields`] keeps
/// it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Number {
    pub field: char,
    pub least: usize,
    pub most: usize,
    pub sign: Sign,
}

/// Which signs a number is read and written with, as Java's `SignStyle`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Sign {
    Never,
    /// `-` only.
    Minus,
    /// `-`, and `+` when it has more digits than the least.
    PastLeast,
}

/// The zones a built-in format reads. It writes `Z` or `+02:00`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ZoneForm {
    /// `Z`, `+02`, `+0200`, `+02:00`, `+02:00:30` or a name such as `Europe/Helsinki`.
    Any,
    /// `Z`, `+02`, `+0200` or `+02:00`.
    Offset,
    /// `Z` or `+02:00`.
    Colon,
}

impl Number {
    /// The width of a number that has a fixed one.
    fn fixed(self) -> Option<usize> {
        (self.least == self.most).then_some(self.least)
    }
}

/// A parsed pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pattern {
    items: Vec<Item>,
    locale: Locale,
    style: Style,
}

/// How strictly the parts of a date must fit together, as Java's `ResolverStyle`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum Style {
    #[default]
    Strict,
    /// February 31st is the last day of February, and 24:00 the next day's midnight.
    Smart,
    /// February 31st is March 2nd.
    Lenient,
}

/// Why a pattern was refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PatternError {
    /// Java refuses it, with this message.
    Invalid(String),
    /// Java accepts it, but it has a letter or width Edgewit does not read.
    Unsupported,
}

/// A date read from text: an instant when the text names its offset, else a local time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Parsed {
    /// Epoch milliseconds.
    Instant(i64),
    /// Epoch milliseconds, and the offset in milliseconds the text named.
    Offset(i64, i64),
    /// Local epoch milliseconds: the time as if it were UTC.
    Local(i64),
}

impl Parsed {
    /// Epoch milliseconds, a local time read as UTC.
    #[must_use]
    pub fn utc(self) -> i64 {
        match self {
            Self::Instant(millis) | Self::Offset(millis, _) | Self::Local(millis) => millis,
        }
    }
}

impl Pattern {
    pub(crate) fn of(items: Vec<Item>, locale: Locale, style: Style) -> Self {
        Self {
            items,
            locale,
            style,
        }
    }

    /// Parses `pattern` with the names of the root; `None` when Java refuses it or it has a letter Edgewit does not
    /// read.
    #[must_use]
    pub fn new(pattern: &str) -> Option<Self> {
        Self::compile(pattern, Locale::ROOT).ok()
    }

    /// The pattern as Java reads with it unless asked to be strict: February 31st is the last day of February.
    #[must_use]
    pub fn smart(self) -> Self {
        Self {
            style: Style::Smart,
            ..self
        }
    }

    /// Parses `pattern`.
    ///
    /// # Errors
    ///
    /// [`PatternError::Invalid`] with Java's message, or [`PatternError::Unsupported`].
    pub fn compile(pattern: &str, locale: Locale) -> Result<Self, PatternError> {
        let mut stack: Vec<Vec<Item>> = vec![Vec::new()];
        let mut chars = pattern.chars().peekable();
        let mut padding = None;
        while let Some(ch) = chars.next() {
            let item = match ch {
                '\'' => Item::Text(quoted(&mut chars, pattern)?),
                '[' => {
                    stack.push(Vec::new());
                    continue;
                }
                ']' => {
                    if stack.len() == 1 {
                        return Err(PatternError::Invalid(
                            "Pattern invalid as it contains ] without previous [".to_owned(),
                        ));
                    }
                    Item::Optional(stack.pop().unwrap_or_default())
                }
                '#' | '{' | '}' => {
                    return Err(PatternError::Invalid(format!(
                        "Pattern includes reserved character: '{ch}'"
                    )));
                }
                ch if ch.is_ascii_alphabetic() => {
                    let mut width = 1;
                    while chars.peek() == Some(&ch) {
                        chars.next();
                        width += 1;
                    }
                    if ch == 'p' {
                        if !chars.peek().is_some_and(char::is_ascii_alphabetic) {
                            return Err(PatternError::Invalid(format!(
                                "Pad letter 'p' must be followed by valid pad pattern: {pattern}"
                            )));
                        }
                        padding = Some(width);
                        continue;
                    }
                    match letters::field(ch, width)? {
                        // Java knows them in every language.
                        Item::ZoneName if !zone_name::has_names(locale) => {
                            return Err(PatternError::Unsupported);
                        }
                        item => item,
                    }
                }
                ch => Item::Text(ch.to_string()),
            };
            let item = match padding.take() {
                Some(width) => Item::Padded(width, Box::new(item)),
                None => item,
            };
            push(stack.last_mut().unwrap_or(&mut Vec::new()), item);
        }
        // Java closes the sections a pattern leaves open.
        while stack.len() > 1 {
            let section = stack.pop().unwrap_or_default();
            push(
                stack.last_mut().unwrap_or(&mut Vec::new()),
                Item::Optional(section),
            );
        }
        Ok(Self::of(
            stack.pop().unwrap_or_default(),
            locale,
            Style::Strict,
        ))
    }
}

/// Adds `item` to `items`, joining adjacent text.
pub(crate) fn push(items: &mut Vec<Item>, item: Item) {
    if let (Some(Item::Text(last)), Item::Text(text)) = (items.last_mut(), &item) {
        last.push_str(text);
        return;
    }
    items.push(item);
}

/// The text of a quoted literal after its opening quote, up to the closing one; `''` is a quote, inside a literal
/// or alone.
fn quoted(
    chars: &mut std::iter::Peekable<std::str::Chars<'_>>,
    pattern: &str,
) -> Result<String, PatternError> {
    if chars.peek() == Some(&'\'') {
        chars.next();
        return Ok("'".to_owned());
    }
    let mut text = String::new();
    loop {
        match chars.next() {
            None => {
                return Err(PatternError::Invalid(format!(
                    "Pattern ends with an incomplete string literal: {pattern}"
                )));
            }
            Some('\'') if chars.peek() == Some(&'\'') => {
                chars.next();
                text.push('\'');
            }
            Some('\'') => return Ok(text),
            Some(ch) => text.push(ch),
        }
    }
}

#[cfg(test)]
mod tests;
