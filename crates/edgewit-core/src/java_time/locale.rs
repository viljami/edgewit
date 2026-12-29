//! Java's `Locale`: the names of eras, quarters, months, weekdays and day halves, and where a week starts. The names are those of
//! Unicode's CLDR 47 (`analysis/tokenizer/thai/LICENSE-UNICODE`), as Java 25 has them; `locale/Extract.java` wrote them
//! to `locale/names.bin`.
//! <https://docs.oracle.com/en/java/javase/25/docs/api/java.base/java/util/Locale.html>

use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
    sync::LazyLock,
};

use flate2::read::ZlibDecoder;

/// What a [`super::Pattern`] writes and reads for names, and how it counts weeks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Locale {
    names: &'static Names,
    pub(super) week: Week,
    pub(super) is_english: bool,
}

/// The names of one or more locales, in the order of [`GROUPS`].
#[derive(Debug, PartialEq, Eq)]
struct Names([&'static str; 146]);

/// The letters with names, the most of them that a group of names is for, and how many names it has. Eras start with
/// that before year 1, weekdays with Monday and halves with the morning.
const GROUPS: [(char, usize, usize); 22] = [
    ('M', 3, 12),
    ('M', 4, 12),
    ('E', 3, 7),
    ('E', 4, 7),
    ('a', 1, 2),
    ('G', 3, 2),
    ('G', 4, 2),
    ('G', 5, 2),
    ('Q', 3, 4),
    ('Q', 4, 4),
    ('Q', 5, 4),
    ('q', 3, 4),
    ('q', 4, 4),
    ('q', 5, 4),
    ('M', 5, 12),
    ('L', 3, 12),
    ('L', 4, 12),
    ('L', 5, 12),
    ('E', 5, 7),
    ('c', 3, 7),
    ('c', 4, 7),
    ('c', 5, 7),
];

/// The weeks of a country.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Week {
    /// The day a week starts with, 0 for Monday.
    pub starts: i64,
    /// How many of its days the first week of a year has at least.
    pub least: i64,
}

#[rustfmt::skip]
static ROOT: Names = Names([
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun",
    "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun",
    "AM", "PM",
    "BCE", "CE", "BCE", "CE", "BCE", "CE",
    "Q1", "Q2", "Q3", "Q4", "Q1", "Q2", "Q3", "Q4", "1", "2", "3", "4",
    "1", "2", "3", "4", "Q1", "Q2", "Q3", "Q4", "1", "2", "3", "4",
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12",
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    "1", "2", "3", "4", "5", "6", "7", "8", "9", "10", "11", "12",
    "M", "T", "W", "T", "F", "S", "S",
    "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun",
    "Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun",
    "M", "T", "W", "T", "F", "S", "S",
]);

/// The weeks of ISO 8601, which OpenSearch gives `Locale.ROOT`.
const ISO: Week = Week {
    starts: 0,
    least: 4,
};

/// The weeks of a language without a country, as Java counts them.
const FROM_SUNDAY: Week = Week {
    starts: 6,
    least: 1,
};

/// What `names.bin` holds.
#[derive(Default)]
struct Table {
    /// The two-letter codes of ISO 639.
    languages: BTreeSet<&'static str>,
    countries: BTreeMap<&'static str, Week>,
    /// By `fr` or `fr_CA`; a country is there only where its names are not its language's.
    names: BTreeMap<&'static str, &'static Names>,
}

static TEXT: LazyLock<String> = LazyLock::new(|| {
    let mut text = String::new();
    // The file is part of the program: reading it cannot fail.
    let _ =
        ZlibDecoder::new(include_bytes!("locale/names.bin").as_slice()).read_to_string(&mut text);
    text
});
static SETS: LazyLock<Vec<Names>> = LazyLock::new(|| {
    let sets = TEXT.lines().skip(2).take_while(|line| !line.is_empty());
    sets.filter_map(Names::read).collect()
});
static TABLE: LazyLock<Table> = LazyLock::new(|| Table::read(&TEXT, &SETS).unwrap_or_default());

impl Names {
    fn read(line: &'static str) -> Option<Self> {
        let names: Vec<&str> = line.split('\t').collect();
        names.try_into().ok().map(Self)
    }
}

impl Table {
    fn read(text: &'static str, sets: &'static [Names]) -> Option<Self> {
        let mut lines = text.lines();
        let languages = lines.next()?.split(' ').collect();
        let countries = lines.next()?.split(' ').map(|country| {
            let (name, week) = country.split_at_checked(2)?;
            let week: i64 = week.parse().ok()?;
            let week = Week {
                starts: week / 10 - 1,
                least: week % 10,
            };
            Some((name, week))
        });
        let countries = countries.collect::<Option<_>>()?;
        let names = lines
            .skip_while(|line| !line.is_empty())
            .skip(1)
            .map(|line| {
                let (locale, at) = line.split_once(' ')?;
                Some((locale, sets.get(at.parse::<usize>().ok()?)?))
            });
        Some(Self {
            languages,
            countries,
            names: names.collect::<Option<_>>()?,
        })
    }
}

impl Locale {
    /// `Locale.ROOT`: months and weekdays have three letters, with `MMMM` and `EEEE` as well, and weeks are those of ISO 8601.
    pub const ROOT: Self = Self {
        names: &ROOT,
        week: ISO,
        is_english: false,
    };

    /// The locale that `tag` names, as [`tag`] shows it; one that Java has no names for is the root.
    #[must_use]
    pub fn of(tag: &str) -> Self {
        // Most dates name no locale, and the names of the others take 2 MB.
        if tag.is_empty() {
            return Self::ROOT;
        }
        let mut parts = tag.split('_');
        let (language, country) = (
            parts.next().unwrap_or_default(),
            parts.next().unwrap_or_default(),
        );
        let Some(own) = TABLE.names.get(language) else {
            return Self::ROOT;
        };
        let there = TABLE.names.get(&*format!("{language}_{country}"));
        Self {
            names: there.unwrap_or(own),
            week: TABLE.countries.get(country).copied().unwrap_or(FROM_SUNDAY),
            is_english: language == "en",
        }
    }

    /// The names that `width` times `letter` stand for: the short ones for three and fewer.
    pub(super) fn names(self, letter: char, width: usize) -> &'static [&'static str] {
        let width = if letter == 'a' { 1 } else { width.max(3) };
        let mut start = 0;
        for (group, group_width, len) in GROUPS {
            if (group, group_width) == (letter, width) {
                return &self.names.0[start..start + len];
            }
            start += len;
        }
        &[]
    }
}

/// `given` as Java's `Locale.toString` shows it: `fr-ca` is `fr_CA`, and the root is empty.
///
/// # Errors
///
/// OpenSearch's message for a text that names no locale.
pub fn tag(given: &str) -> Result<String, String> {
    let separator = given.chars().find(|ch| ['-', '_'].contains(ch));
    let parts: Vec<&str> = given.split(separator.unwrap_or('-')).collect();
    let (given, country, variant) = match *parts {
        [root] if root.eq_ignore_ascii_case("root") => return Ok(String::new()),
        [language] => (language, "", ""),
        [language, country] => (language, country, ""),
        [language, country, variant] => (language, country, variant),
        _ => {
            return Err(format!(
                "Locales can have at most 3 parts but got {}: [{}]",
                parts.len(),
                parts.join(", ")
            ));
        }
    };
    let ill_formed =
        |part: &str, text: &str| Err(format!("Ill-formed {part}: {text} [at index 0]"));
    if !(given.is_empty() || is_language(given)) {
        return ill_formed("language", given);
    }
    if !(country.is_empty() || is_country(country)) {
        return ill_formed("region", country);
    }
    // Java also takes `abcde-fghij`, which OpenSearch then shows as a locale of four parts and cannot read again.
    if !(variant.is_empty() || is_variant(variant)) {
        return ill_formed("variant", variant);
    }
    let language = given.to_ascii_lowercase();
    let language = current(&language);
    if !matches!(language.len(), 0 | 3) && !TABLE.languages.contains(language) {
        return Err(format!("Unknown language: {given}"));
    }
    let shown = country.to_ascii_uppercase();
    if !shown.is_empty() && !TABLE.countries.contains_key(&*shown) {
        return Err(format!("Unknown country: {country}"));
    }
    Ok(match (language, &*shown, variant) {
        // Java shows no variant alone.
        ("", "", _) => String::new(),
        (language, "", "") => language.to_owned(),
        (language, country, "") => format!("{language}_{country}"),
        (language, country, variant) => format!("{language}_{country}_{variant}"),
    })
}

/// The IETF language tag `given`, such as `fr-CA`, as [`tag`] shows a locale; `None` for one that is not well formed or
/// goes on with a script or an extension. As in Java, the language and the country need not exist.
#[must_use]
pub fn language_tag(given: &str) -> Option<String> {
    let mut parts = given.split('-').peekable();
    let language = parts.next().filter(|part| is_language(part))?;
    let country = parts.next_if(|part| is_country(part)).unwrap_or_default();
    if !parts.all(is_variant) {
        return None;
    }
    let (language, country) = (language.to_ascii_lowercase(), country.to_ascii_uppercase());
    Some(format!("{}_{country}", current(&language)))
}

fn is_language(text: &str) -> bool {
    (2..=8).contains(&text.len()) && letters(text)
}

fn is_country(text: &str) -> bool {
    text.len() == 2 && letters(text) || text.len() == 3 && digits(text)
}

fn is_variant(text: &str) -> bool {
    let long_enough = match text.as_bytes() {
        [first, _, _, _] => first.is_ascii_digit(),
        bytes => (5..=8).contains(&bytes.len()),
    };
    long_enough && text.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn letters(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_alphabetic())
}

fn digits(text: &str) -> bool {
    text.bytes().all(|byte| byte.is_ascii_digit())
}

/// The code of a `language` that ISO 639 gave another one.
fn current(language: &str) -> &str {
    match language {
        "iw" => "he",
        "in" => "id",
        "ji" => "yi",
        other => other,
    }
}

#[cfg(test)]
mod tests;
