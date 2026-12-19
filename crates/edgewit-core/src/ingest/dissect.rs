//! Dissect: splits a string on the delimiters between the `%{key}`s of a pattern, as OpenSearch's `DissectParser`
//! does, with its key modifiers: `%{+key}` and `%{+key/2}` append, `%{*name}` and `%{&name}` make a key from a value,
//! `%{?key}` and `%{}` skip, and `%{key->}` skips repeated delimiters after the key.
//! <https://docs.opensearch.org/3.10/ingest-pipelines/processors/dissect/>

use std::sync::LazyLock;

use fancy_regex::Regex;

use crate::error::{ErrorKind, IndexError};

fn regex(pattern: &str) -> Regex {
    Regex::new(pattern).unwrap_or_else(|_| unreachable!("a fixed pattern compiles"))
}

static KEY_DELIMITER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?s)%\{([^}]*?)\}(.+?(?=%\{)|.*$)"));
static LEFT_MODIFIER: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)([+*&?])(.*?)(->)?$"));
static RIGHT_PADDING: LazyLock<Regex> = LazyLock::new(|| regex(r"(?s)^(.*?)(->)?$"));
static APPEND_WITH_ORDER: LazyLock<Regex> =
    LazyLock::new(|| regex(r"(?s)[+](.*?)(/)([0-9]+)(->)?$"));

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Modifier {
    None,
    AppendWithOrder,
    Append,
    FieldName,
    FieldValue,
    NamedSkip,
}

impl Modifier {
    fn of(ch: char) -> Self {
        match ch {
            '/' => Self::AppendWithOrder,
            '+' => Self::Append,
            '*' => Self::FieldName,
            '&' => Self::FieldValue,
            _ => Self::NamedSkip,
        }
    }
}

#[derive(Debug, Clone)]
struct Key {
    name: String,
    modifier: Modifier,
    skip: bool,
    skip_right_padding: bool,
    append_position: i32,
}

/// A parsed dissect pattern.
#[derive(Debug)]
pub struct Dissect {
    pattern: String,
    leading: String,
    pairs: Vec<(Key, String)>,
    max_matches: usize,
    max_results: usize,
    separator: String,
}

/// OpenSearch's error for a pattern it cannot parse: a Java exception it wraps as `exception`.
fn wrapped(class: &str, kind: ErrorKind, reason: String) -> IndexError {
    IndexError::of(
        ErrorKind::Exception,
        format!("org.opensearch.dissect.DissectException${class}: {reason}"),
    )
    .with_caused_by(IndexError::of(kind, reason))
}

fn pattern_error(pattern: &str, reason: &str) -> IndexError {
    wrapped(
        "PatternParse",
        ErrorKind::PatternParse,
        format!("Unable to parse pattern: {pattern} Reason: {reason}"),
    )
}

fn key_error(key: &str, reason: &str) -> IndexError {
    wrapped(
        "KeyParse",
        ErrorKind::KeyParse,
        format!("Unable to parse key: {key} Reason: {reason}"),
    )
}

impl Key {
    fn parse(key: &str) -> Result<Self, IndexError> {
        let mut modifier = Modifier::None;
        let mut count = 0;
        for ch in key.chars().filter(|ch| "/+*&?".contains(*ch)) {
            let previous = modifier;
            modifier = Modifier::of(ch);
            count += 1;
            if count > 1 && !(previous == Modifier::Append && modifier == Modifier::AppendWithOrder)
            {
                return Err(key_error(key, "multiple modifiers are not allowed."));
            }
        }
        let mut parsed = Self {
            name: String::new(),
            modifier,
            skip: key.is_empty(),
            skip_right_padding: false,
            append_position: 0,
        };
        let (regex, name_group, padding_group) = match modifier {
            Modifier::None => (&*RIGHT_PADDING, 1, 2),
            Modifier::AppendWithOrder => (&*APPEND_WITH_ORDER, 1, 4),
            _ => (&*LEFT_MODIFIER, 2, 3),
        };
        let found = regex.captures(key).ok().flatten();
        let Some(found) = found else {
            return Err(key_error(key, "The key name could be determined"));
        };
        found
            .get(name_group)
            .map_or("", |name| name.as_str())
            .clone_into(&mut parsed.name);
        parsed.skip_right_padding = found.get(padding_group).is_some();
        if modifier == Modifier::AppendWithOrder {
            parsed.append_position = found
                .get(3)
                .and_then(|position| position.as_str().parse::<i16>().ok())
                .map_or(0, i32::from);
        }
        match modifier {
            Modifier::None => parsed.skip = parsed.name.is_empty(),
            Modifier::NamedSkip => parsed.skip = true,
            _ => {}
        }
        if parsed.name.is_empty() && !parsed.skip {
            return Err(key_error(key, "The key name could be determined"));
        }
        Ok(parsed)
    }
}

impl Dissect {
    /// Parses `pattern`, whose appended values are joined with `separator`.
    ///
    /// # Errors
    ///
    /// OpenSearch's `exception` wrapping a `pattern_parse` or `key_parse`.
    pub fn new(pattern: &str, separator: &str) -> Result<Self, IndexError> {
        let leading = match pattern.find('%') {
            Some(at) if !pattern[..at].contains('\n') => &pattern[..at],
            _ => "",
        };
        let mut pairs = Vec::new();
        for found in KEY_DELIMITER.captures_iter(&pattern[leading.len()..]) {
            let found = found.map_err(|error| pattern_error(pattern, &error.to_string()))?;
            let key = Key::parse(found.get(1).map_or("", |key| key.as_str()))?;
            pairs.push((
                key,
                found
                    .get(2)
                    .map_or("", |delimiter| delimiter.as_str())
                    .to_owned(),
            ));
        }
        let max_matches = pairs.len();
        let mut names: Vec<&str> = pairs
            .iter()
            .filter(|(key, _)| !key.skip)
            .map(|(key, _)| key.name.as_str())
            .collect();
        names.sort_unstable();
        names.dedup();
        let max_results = names.len();
        if max_matches == 0 || max_results == 0 {
            return Err(pattern_error(
                pattern,
                "Unable to find any keys or delimiters.",
            ));
        }
        // A plain key that shares its name with an appending one appends too.
        let appended: Vec<String> = pairs
            .iter()
            .filter(|(key, _)| matches!(key.modifier, Modifier::Append | Modifier::AppendWithOrder))
            .map(|(key, _)| key.name.clone())
            .collect();
        for (key, _) in &mut pairs {
            if key.modifier == Modifier::None && appended.contains(&key.name) {
                key.modifier = Modifier::Append;
            }
        }
        let mut references: Vec<&str> = pairs
            .iter()
            .filter(|(key, _)| matches!(key.modifier, Modifier::FieldName | Modifier::FieldValue))
            .map(|(key, _)| key.name.as_str())
            .collect();
        references.sort_unstable();
        for name in &references {
            let count = references.iter().filter(|other| *other == name).count();
            if count != 2 {
                let listed = vec![*name; count].join(",");
                return Err(pattern_error(
                    pattern,
                    &format!(
                        "Found invalid key/reference associations: '{listed}' Please ensure each '*<key>' is matched with a matching '&<key>"
                    ),
                ));
            }
        }
        Ok(Self {
            pattern: pattern.to_owned(),
            leading: leading.to_owned(),
            pairs,
            max_matches,
            max_results,
            separator: separator.to_owned(),
        })
    }

    /// The fields `input` dissects into.
    ///
    /// # Errors
    ///
    /// OpenSearch's `find_match` when `input` does not fit the pattern.
    pub fn parse(&self, input: &str) -> Result<Vec<(String, String)>, IndexError> {
        let mut found = Found::new(&self.separator);
        let bytes = input.as_bytes();
        if bytes.len() > self.leading.len() && input.starts_with(&self.leading) {
            self.walk(bytes, &mut found);
        }
        let results = found.results();
        if found.matches != self.max_matches || results.len() != self.max_results {
            return Err(IndexError::of(
                ErrorKind::FindMatch,
                format!(
                    "Unable to find match for dissect pattern: {} against source: {input}",
                    self.pattern
                ),
            ));
        }
        Ok(results)
    }

    /// OpenSearch's walk over `input`: each key takes the bytes up to its delimiter.
    fn walk(&self, input: &[u8], found: &mut Found) {
        let text = |from: usize, to: usize| String::from_utf8_lossy(&input[from..to]).into_owned();
        let matches_at = |at: usize, delimiter: &[u8]| {
            !delimiter.is_empty() && input.get(at..at + delimiter.len()) == Some(delimiter)
        };
        let mut pairs = self.pairs.iter();
        let Some(mut pair) = pairs.next() else {
            return;
        };
        let mut delimiter = pair.1.as_bytes();
        let mut at = self.leading.len();
        let mut start = at;
        while at < input.len() {
            if !matches_at(at, delimiter) {
                at += 1;
                continue;
            }
            found.add(&pair.0, text(start, at));
            at += delimiter.len();
            // Repeated delimiters: skipped after `->`, else each gives the next key an empty value.
            while at < input.len() && matches_at(at, delimiter) {
                at += delimiter.len();
                if !pair.0.skip_right_padding {
                    let Some(next) = pairs.next() else {
                        break;
                    };
                    pair = next;
                    found.add(&pair.0, String::new());
                }
            }
            let Some(next) = pairs.next() else {
                break;
            };
            pair = next;
            delimiter = pair.1.as_bytes();
            start = at;
        }
        if found.matches != self.max_matches && delimiter.is_empty() {
            found.add(&pair.0, text(start, input.len()));
        }
    }
}

/// OpenSearch's `DissectMatch`: the values found so far.
struct Found<'a> {
    separator: &'a str,
    matches: usize,
    simple: Vec<(String, String)>,
    references: Vec<(String, Option<String>, Option<String>)>,
    appended: Vec<(String, Vec<(i32, String)>)>,
    implicit_order: i32,
}

impl<'a> Found<'a> {
    fn new(separator: &'a str) -> Self {
        Self {
            separator,
            matches: 0,
            simple: Vec::new(),
            references: Vec::new(),
            appended: Vec::new(),
            implicit_order: -1000,
        }
    }

    fn add(&mut self, key: &Key, value: String) {
        self.matches += 1;
        if key.skip {
            return;
        }
        let order = match key.modifier {
            Modifier::None => {
                self.simple.retain(|(name, _)| *name != key.name);
                self.simple.push((key.name.clone(), value));
                return;
            }
            Modifier::FieldName | Modifier::FieldValue => {
                let at = if let Some(at) = self
                    .references
                    .iter()
                    .position(|(name, ..)| *name == key.name)
                {
                    at
                } else {
                    self.references.push((key.name.clone(), None, None));
                    self.references.len() - 1
                };
                let reference = &mut self.references[at];
                if key.modifier == Modifier::FieldName {
                    reference.1 = Some(value);
                } else {
                    reference.2 = Some(value);
                }
                return;
            }
            Modifier::Append => {
                self.implicit_order += 1;
                self.implicit_order - 1
            }
            Modifier::AppendWithOrder => key.append_position,
            Modifier::NamedSkip => return,
        };
        match self.appended.iter_mut().find(|(name, _)| *name == key.name) {
            Some((_, values)) => values.push((order, value)),
            None => self.appended.push((key.name.clone(), vec![(order, value)])),
        }
    }

    fn results(&self) -> Vec<(String, String)> {
        let mut results: Vec<(String, String)> = Vec::new();
        let mut put = |name: String, value: String| {
            results.retain(|(existing, _)| *existing != name);
            results.push((name, value));
        };
        for (name, value) in &self.simple {
            put(name.clone(), value.clone());
        }
        for (_, name, value) in &self.references {
            if let (Some(name), Some(value)) = (name, value) {
                put(name.clone(), value.clone());
            }
        }
        for (name, values) in &self.appended {
            let mut values = values.clone();
            values.sort_by_key(|(order, _)| *order);
            let joined: Vec<String> = values.into_iter().map(|(_, value)| value).collect();
            put(name.clone(), joined.join(self.separator));
        }
        results
    }
}

#[cfg(test)]
mod tests;
