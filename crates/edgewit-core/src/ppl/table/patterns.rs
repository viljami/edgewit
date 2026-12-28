//! `patterns` (ADR 0417): the lines of a field by what they have in common.

pub mod brain;
mod tokens;

use std::collections::HashMap;

use serde_json::{Map, Value};

use self::{
    brain::Options,
    tokens::{Mark, Parts},
};
use super::Table;
use crate::{
    analysis::budget::Budget,
    breaker,
    java_regex::{JavaRegex, Replacement},
    mapping::{FieldType, Properties},
    ppl::{command::Patterns, illegal, refused},
    sql::{
        SqlError,
        expression::{Context, Dialect},
        grouped,
        kind::Kind,
        memory::{self, Kept},
    },
};

const COUNT: &str = "pattern_count";
const TOKENS: &str = "tokens";
const SAMPLES: &str = "sample_logs";
const WHAT: &str = "patterns";

/// The rows with the same values of the fields after `by`.
#[derive(Default)]
struct Group {
    by: Vec<Value>,
    rows: Vec<usize>,
}

/// A row for each pattern.
struct Found {
    by: Vec<Value>,
    pattern: String,
    count: u64,
    tokens: Map<String, Value>,
    samples: Vec<String>,
}

impl Table {
    pub(super) fn patterns(self, patterns: &Patterns) -> Result<Self, SqlError> {
        let lines = self.lines_of(patterns)?;
        let mut kept = Kept::default();
        let size = lines.iter().flatten().map(String::len).sum();
        kept.grew(size, WHAT, Dialect::Ppl)?;
        match (patterns.is_brain, patterns.is_grouped) {
            (false, false) => self.replaced_by_marks(patterns, &lines, &mut kept),
            (true, false) => self.told_apart(patterns, &lines, &mut kept),
            (is_brain, true) => {
                let mut found = Vec::new();
                for group in self.groups(&patterns.by)? {
                    let lines = group.rows.iter().map(|row| lines[*row].as_deref());
                    if is_brain {
                        compared(patterns, &group.by, lines, &mut found);
                    } else {
                        marked(patterns, &group.by, lines, &mut found)?;
                    }
                }
                self.of_found(patterns, found)
            }
        }
    }

    /// The text of each row.
    fn lines_of(&self, patterns: &Patterns) -> Result<Vec<Option<String>>, SqlError> {
        let bound = self.bound(&patterns.field)?;
        if !bound.kind.is_string() && bound.kind != Kind::Undefined {
            let (function, takes, rest) = if patterns.is_brain {
                (
                    "INTERNAL_PATTERN_PARSER",
                    "{[STRING,ARRAY,BOOLEAN]|[STRING,STRING]|[STRING,ARRAY]}",
                    "ARRAY,BOOLEAN",
                )
            } else {
                ("REPLACE", "{[STRING,STRING,STRING]}", "STRING,STRING")
            };
            return Err(refused(
                "ExpressionEvaluationException",
                format!(
                    "{function} function expects {takes}, but got [{},{rest}]",
                    bound.kind.core()
                ),
            ));
        }
        let context = Context::new(Dialect::Ppl);
        let lines = self.rows.iter().map(|row| {
            let field = |field: &str| row.get(field).cloned().unwrap_or(Value::Null);
            Ok(match bound.evaluate(&context, &field)? {
                Value::String(line) => Some(line),
                _ => None,
            })
        });
        lines.collect()
    }

    /// The rows by the values of `by`, in the order of these.
    fn groups(&self, by: &[String]) -> Result<Vec<Group>, SqlError> {
        for field in by {
            self.field(field)?;
        }
        let mut groups: Vec<Group> = Vec::new();
        let mut at: HashMap<String, usize> = HashMap::new();
        for (number, row) in self.rows.iter().enumerate() {
            let values: Vec<Value> = by
                .iter()
                .map(|field| row.get(field).cloned().unwrap_or_default())
                .collect();
            let key = serde_json::to_string(&values).unwrap_or_default();
            let place = *at.entry(key).or_insert(groups.len());
            if place == groups.len() {
                groups.push(Group {
                    by: values,
                    rows: Vec::new(),
                });
            }
            groups[place].rows.push(number);
        }
        groups.sort_by(|one, other| {
            let pairs = one.by.iter().zip(&other.by);
            pairs
                .map(|pair| grouped::compare_values(pair, true, true))
                .find(|order| order.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        Ok(groups)
    }

    /// Each row with its line, in which the marks stand for what `pattern` finds.
    fn replaced_by_marks(
        mut self,
        patterns: &Patterns,
        lines: &[Option<String>],
        kept: &mut Kept,
    ) -> Result<Self, SqlError> {
        let marker = marker(patterns)?;
        for (row, line) in self.rows.iter_mut().zip(lines) {
            let line = line.as_deref().unwrap_or_default();
            let pattern = with_marks(&marker, line)?;
            let mut tokens = Map::new();
            let pattern = if patterns.is_numbered {
                numbered(&pattern, [line], &mut tokens)
            } else {
                pattern
            };
            put(row, patterns, Some(pattern), tokens, kept)?;
        }
        Ok(self.with_patterns(patterns))
    }

    /// Each row with the pattern of its line, among those of its group.
    fn told_apart(
        mut self,
        patterns: &Patterns,
        lines: &[Option<String>],
        kept: &mut Kept,
    ) -> Result<Self, SqlError> {
        for group in self.groups(&patterns.by)? {
            let texts: Vec<&str> = group
                .rows
                .iter()
                .filter_map(|row| lines[*row].as_deref())
                .collect();
            memory::check(Dialect::Ppl)?;
            let found: Vec<Vec<String>> = brain::patterns(&texts, &options(patterns))
                .into_iter()
                .map(|found| {
                    let shown = if patterns.is_numbered {
                        Parts::read(&found.text, Mark::Star).numbered()
                    } else {
                        found.text
                    };
                    shown.split(' ').map(str::to_owned).collect()
                })
                .collect();
            for number in group.rows {
                let line = lines[number].as_deref().unwrap_or_default();
                let mut tokens = Map::new();
                let pattern = if is_blank(line) {
                    Some(String::new())
                } else {
                    best(&found, &brain::words(line)).map(|pattern| pattern.join(" "))
                };
                if let Some(pattern) = pattern.as_ref().filter(|_| patterns.is_numbered) {
                    Parts::read(pattern, Mark::Number).values(line, &mut tokens);
                }
                put(&mut self.rows[number], patterns, pattern, tokens, kept)?;
            }
        }
        Ok(self.with_patterns(patterns))
    }

    /// The table with the columns that `put` filled.
    fn with_patterns(mut self, patterns: &Patterns) -> Self {
        self.set(&patterns.name, FieldType::Keyword);
        if patterns.is_numbered {
            self.set(TOKENS, FieldType::Object(Properties::default()));
        }
        self
    }

    /// The rows of `found`, instead of these.
    fn of_found(self, patterns: &Patterns, found: Vec<Found>) -> Result<Self, SqlError> {
        let mut columns = Vec::new();
        for name in &patterns.by {
            columns.push(self.field(name)?);
        }
        columns.push(super::column(patterns.name.clone(), FieldType::Keyword));
        columns.push(super::column(COUNT.to_owned(), FieldType::Long));
        if patterns.is_numbered {
            let object = FieldType::Object(Properties::default());
            columns.push(super::column(TOKENS.to_owned(), object));
        }
        let samples = Kind::list(FieldType::Keyword);
        columns.push(super::column(SAMPLES.to_owned(), samples));
        let rows = found.into_iter().map(|found| {
            let mut row = found.by;
            row.push(found.pattern.into());
            row.push(found.count.into());
            if patterns.is_numbered {
                row.push(found.tokens.into());
            }
            row.push(found.samples.into());
            row
        });
        Ok(Self::of_groups(columns, rows.collect()))
    }
}

fn options(patterns: &Patterns) -> Options {
    Options {
        share: patterns.share,
        words: patterns.words,
        samples: patterns.samples,
        at_once: patterns.at_once,
    }
}

/// Java's `isBlank`.
fn is_blank(line: &str) -> bool {
    line.chars().all(char::is_whitespace)
}

/// The regular expression of the command, if it has one, and what stands for its matches.
type Marker = Option<(JavaRegex, Replacement)>;

fn marker(patterns: &Patterns) -> Result<Marker, SqlError> {
    let Some(pattern) = &patterns.pattern else {
        return Ok(None);
    };
    let regex = JavaRegex::new(pattern, "").map_err(|error| {
        let why = error.reason;
        refused(
            "ExpressionEvaluationException",
            format!(
                "Cannot resolve function: REPLACE, arguments: [STRING,STRING,STRING], caused by: Invalid regex pattern '{pattern}': {why}"
            ),
        )
    })?;
    let marks = regex
        .replacement(brain::VARIES)
        .map_err(|error| illegal(&error.reason))?;
    Ok(Some((regex, marks)))
}

/// `line` with `<*>` for what the regular expression finds, or else for each run of letters and digits.
fn with_marks(marker: &Marker, line: &str) -> Result<String, SqlError> {
    if let Some((regex, marks)) = marker {
        let mut budget = Budget::default();
        let text = regex.replace(line, marks, true, &mut budget);
        return if budget.is_spent() {
            Err(illegal("The text with its replacements is too long"))
        } else {
            Ok(text)
        };
    }
    let mut out = String::with_capacity(line.len());
    let mut is_in = false;
    for sign in line.chars() {
        if !sign.is_ascii_alphanumeric() {
            out.push(sign);
        } else if !is_in {
            out.push_str(brain::VARIES);
        }
        is_in = sign.is_ascii_alphanumeric();
    }
    Ok(out)
}

/// `pattern` with numbers for its marks, and in `tokens` what `lines` have there.
fn numbered<'a>(
    pattern: &str,
    lines: impl IntoIterator<Item = &'a str>,
    tokens: &mut Map<String, Value>,
) -> String {
    if is_blank(pattern) {
        return String::new();
    }
    let parts = Parts::read(pattern, Mark::Star);
    for line in lines {
        parts.values(line, tokens);
    }
    parts.numbered()
}

fn put(
    row: &mut Map<String, Value>,
    patterns: &Patterns,
    pattern: Option<String>,
    tokens: Map<String, Value>,
    kept: &mut Kept,
) -> Result<(), SqlError> {
    let pattern = pattern.map_or(Value::Null, Value::String);
    kept.grew(breaker::size_of(&pattern), WHAT, Dialect::Ppl)?;
    row.insert(patterns.name.clone(), pattern);
    if patterns.is_numbered {
        kept.grew(breaker::size_of_map(&tokens), WHAT, Dialect::Ppl)?;
        row.insert(TOKENS.to_owned(), tokens.into());
    }
    Ok(())
}

/// Of the patterns `found` with as many words as a line has, the first of those that share the most with it.
fn best<'a>(found: &'a [Vec<String>], words: &[String]) -> Option<&'a Vec<String>> {
    let shared = |pattern: &[String]| {
        let pairs = pattern.iter().zip(words);
        let same = pairs.filter(|(own, word)| {
            own == word || (word.starts_with("<*") && own.starts_with("<token"))
        });
        same.count()
    };
    let as_long = found.iter().filter(|pattern| pattern.len() == words.len());
    // Of equals, `max_by_key` takes the last.
    as_long.rev().max_by_key(|pattern| shared(pattern))
}

/// Adds the patterns of `lines`, the most frequent first.
fn compared<'a>(
    patterns: &Patterns,
    by: &[Value],
    lines: impl Iterator<Item = Option<&'a str>>,
    out: &mut Vec<Found>,
) {
    let lines: Vec<&str> = lines.flatten().collect();
    for found in brain::patterns(&lines, &options(patterns)) {
        let mut tokens = Map::new();
        let pattern = if patterns.is_numbered {
            numbered(&found.text, found.samples.iter().copied(), &mut tokens)
        } else {
            found.text
        };
        out.push(Found {
            by: by.to_vec(),
            pattern,
            count: found.count,
            tokens,
            samples: found.samples.into_iter().map(str::to_owned).collect(),
        });
    }
}

/// Adds what is left of `lines` with marks, in the order of these texts.
fn marked<'a>(
    patterns: &Patterns,
    by: &[Value],
    lines: impl Iterator<Item = Option<&'a str>>,
    out: &mut Vec<Found>,
) -> Result<(), SqlError> {
    let marker = marker(patterns)?;
    let mut found: std::collections::BTreeMap<String, (u64, Vec<String>)> =
        std::collections::BTreeMap::new();
    for line in lines {
        let pattern = with_marks(&marker, line.unwrap_or_default())?;
        let (count, samples) = found.entry(pattern).or_default();
        let is_shown = samples.len() < patterns.samples;
        *count += 1;
        samples.extend(line.filter(|_| is_shown).map(str::to_owned));
    }
    for (pattern, (count, samples)) in found {
        let mut tokens = Map::new();
        let pattern = if patterns.is_numbered {
            numbered(&pattern, samples.iter().map(String::as_str), &mut tokens)
        } else {
            pattern
        };
        out.push(Found {
            by: by.to_vec(),
            pattern,
            count,
            tokens,
            samples,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests;
