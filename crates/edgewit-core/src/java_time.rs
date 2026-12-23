//! Java `DateTimeFormatter` patterns, as OpenSearch reads and writes dates with them: in a date field's `format`, a
//! query's or aggregation's `format`, and the ingest `date` and `date_index_name` processors.
//!
//! Letters: `y` and `u` (year; `yy` is 2000–2099), `M` (`MM`, or `MMM` for `Jan`), `d`, `D` (day of year), `H`, `h`
//! with `a` (`AM`/`PM`), `m`, `s`, `S` to `SSSSSSSSS`, `E` (`Mon`), `Z` (`+0200`; `ZZZZZ` is `Z` or `+02:00`), `X` to
//! `XXX` (`Z`, `+02`, `+0200` or `+02:00`) and `x` to `xxx` (the same without `Z`); quoted text and `[optional]`
//! sections. For `Locale.ROOT` also `YYYY`, `w` and `e` (the ISO week's year, the week and the weekday). A single letter reads a number of any width and a doubled one exactly two digits, as Java does; a run of
//! digits shared by adjacent numbers leaves the fixed-width ones theirs (`yyyyMMdd`).
//!
//! Mappings and queries use OpenSearch's `Locale.ROOT`: month and day names are their three-letter forms, also for
//! `MMMM` and `EEEE`, and names and `AM`/`PM` must match their case. The ingest processors use `Locale.ENGLISH`:
//! `MMMM` is `January`, and names match in any case.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/time/format/DateTimeFormatter.html>

mod read;
mod resolve;
mod write;

pub(crate) use read::Read;
pub(crate) use write::iso;

/// The most digits of a number of any width, as in Java.
const MOST_DIGITS: usize = 19;

/// The letters Java knows and Edgewit does not read: a pattern with one is valid, but not supported.
const UNSUPPORTED_LETTERS: &str = "GQqLWckKFBgnNAVvzOp";

pub(crate) const MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
pub(crate) const DAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];

/// How month and day names, and `AM`/`PM`, are written and read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Names {
    /// `Locale.ROOT`: three-letter names in their case.
    Root,
    /// `Locale.ENGLISH`: whole names from four letters on, in any case.
    English,
}

/// One piece of a pattern.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Item {
    Number(Number),
    /// `yy`: the last two digits of a year from 2000 on.
    ShortYear,
    /// The digits after the point, from `least` to `most` of them.
    Fraction {
        least: usize,
        most: usize,
    },
    /// The name of a month (`M`) or a weekday (`E`), as this many letters ask it.
    Name(char, usize),
    /// `AM` or `PM`.
    Half,
    /// An offset as `Z`, `X` or `x` write it, this many times.
    Offset(char, usize),
    /// A zone at the end of a built-in format.
    Zone(ZoneForm),
    Text(String),
    /// From here on, the case of texts and zones does not matter.
    AnyCase,
    /// A `[section]` that is read when it matches and always written.
    Optional(Vec<Item>),
}

/// A number from `least` to `most` digits wide. `field` is the pattern letter of what it counts; `x`, `w` and `e` are
/// the ISO week's year, the week and the weekday.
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
    names: Names,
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
    pub(crate) fn of(items: Vec<Item>, names: Names, style: Style) -> Self {
        Self {
            items,
            names,
            style,
        }
    }

    /// Parses `pattern` with English names, as the ingest processors use it; `None` when Java refuses it or it has
    /// a letter Edgewit does not read.
    #[must_use]
    pub fn new(pattern: &str) -> Option<Self> {
        Self::compile(pattern, Names::English).ok()
    }

    /// Parses `pattern`.
    ///
    /// # Errors
    ///
    /// [`PatternError::Invalid`] with Java's message, or [`PatternError::Unsupported`].
    pub fn compile(pattern: &str, names: Names) -> Result<Self, PatternError> {
        let mut stack: Vec<Vec<Item>> = vec![Vec::new()];
        let mut chars = pattern.chars().peekable();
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
                    field(ch, width, names)?
                }
                ch => Item::Text(ch.to_string()),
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
            names,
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

/// The field for `width` times `letter`, or Java's refusal.
fn field(letter: char, width: usize, names: Names) -> Result<Item, PatternError> {
    let most = match letter {
        'y' | 'u' | 'Y' => usize::MAX,
        'd' | 'H' | 'h' | 'm' | 's' | 'w' => 2,
        'a' => 1,
        'D' => 3,
        'S' => {
            if width > 9 {
                return Err(PatternError::Invalid(format!(
                    "Minimum width must be from 0 to 9 inclusive but was {width}"
                )));
            }
            9
        }
        'M' | 'E' | 'Z' | 'X' | 'x' | 'e' => 5,
        letter if UNSUPPORTED_LETTERS.contains(letter) => return Err(PatternError::Unsupported),
        letter => {
            return Err(PatternError::Invalid(format!(
                "Unknown pattern letter: {letter}"
            )));
        }
    };
    if width > most {
        return Err(PatternError::Invalid(format!(
            "Too many pattern letters: {letter}"
        )));
    }
    // Narrow names, offsets with seconds or a `GMT` prefix, and weeks that do not start on Monday.
    let unsupported = match letter {
        'M' | 'E' => width == 5,
        'Z' => width == 4,
        'X' | 'x' => width >= 4,
        'Y' => names == Names::English || width < 4,
        'w' => names == Names::English,
        'e' => names == Names::English || width > 1,
        _ => false,
    };
    if unsupported {
        return Err(PatternError::Unsupported);
    }
    let number = |least, most, sign| {
        Item::Number(Number {
            field: if letter == 'Y' { 'x' } else { letter },
            least,
            most,
            sign,
        })
    };
    Ok(match (letter, width) {
        ('y' | 'u', 2) => Item::ShortYear,
        ('y' | 'u' | 'Y', 4..) => number(width, MOST_DIGITS.max(width), Sign::PastLeast),
        ('S', _) => Item::Fraction {
            least: width,
            most: width,
        },
        ('M' | 'E', 3..) | ('E', _) => Item::Name(letter, width),
        ('a', _) => Item::Half,
        ('Z' | 'X' | 'x', _) => Item::Offset(letter, width),
        ('D', 2..) => number(width, 3, Sign::Never),
        ('w', 1) => number(1, 2, Sign::Never),
        ('e', _) => number(1, 1, Sign::Never),
        ('y' | 'u', _) | (_, 1) => number(width, MOST_DIGITS, Sign::Minus),
        _ => number(width, width, Sign::Never),
    })
}

/// A month or day name as `width` letters ask it in `names`.
pub(crate) fn name(full: &str, width: usize, names: Names) -> &str {
    if width >= 4 && names == Names::English {
        full
    } else {
        &full[..3]
    }
}

#[cfg(test)]
mod tests;
