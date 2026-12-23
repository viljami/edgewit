//! Java's regular expressions (`java.util.regex`), run by `fancy-regex`: `\d`, `\w`, `\s` and `\b` are ASCII there, `\h`
//! is a space or a tab, and `\p{Alpha}` and its like are POSIX classes. Also Java's replacement text.
//! <https://docs.oracle.com/en/java/javase/21/docs/api/java.base/java/util/regex/Pattern.html>

use fancy_regex::{Captures, Regex};

use crate::{
    analysis::{
        budget::{Budget, PLACED},
        offsets::Edit,
    },
    error::IndexError,
};
use translate::{Flag, Flags, LAST_LINE_END, WORD_BOUNDARY, translate};

pub use replacement::Replacement;

mod replacement;
mod translate;

/// A compiled Java regular expression. Two are equal when they are written the same.
#[derive(Debug, Clone)]
pub struct JavaRegex {
    source: String,
    regex: Regex,
}

/// Java's `pattern` in the syntax of `regex-automata`, for one without look-around or back references.
///
/// # Errors
///
/// `illegal_argument_exception` for syntax Edgewit does not read.
pub(crate) fn plain(pattern: &str, ignore_case: bool) -> Result<String, IndexError> {
    let mut flags = Flags::default();
    flags.set(Flag::Insensitive, ignore_case);
    // Both mean the same without look-around, but for a text that ends with a line end.
    Ok(translate(pattern, flags)?
        .replace(WORD_BOUNDARY, r"(?-u:\b)")
        .replace(LAST_LINE_END, r"\z"))
}

impl PartialEq for JavaRegex {
    fn eq(&self, other: &Self) -> bool {
        self.source == other.source
    }
}

impl Eq for JavaRegex {}

impl JavaRegex {
    /// Compiles `pattern` with `flags`, such as `CASE_INSENSITIVE|DOTALL`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` for a flag Java does not have, or an expression that does not compile.
    pub fn new(pattern: &str, flags: &str) -> Result<Self, IndexError> {
        let mut on = Flags::default();
        let mut literal = false;
        for flag in flags
            .split('|')
            .map(str::trim)
            .filter(|flag| !flag.is_empty())
        {
            let flag = flag.to_uppercase();
            match flag.as_str() {
                "CASE_INSENSITIVE" => on.set(Flag::Insensitive, true),
                "UNICODE_CASE" => on.set(Flag::UnicodeCase, true),
                "MULTILINE" => on.set(Flag::Lines, true),
                "DOTALL" => on.set(Flag::All, true),
                "COMMENTS" => on.set(Flag::Comments, true),
                "UNIX_LINES" => on.set(Flag::Unix, true),
                "LITERAL" => literal = true,
                "CANON_EQ" | "UNICODE_CHARACTER_CLASS" => {
                    return Err(IndexError::illegal_argument(format!(
                        "the regular expression flag [{flag}] is not supported by Edgewit"
                    )));
                }
                _ => {
                    return Err(IndexError::illegal_argument(format!(
                        "Unknown regex flag [{flag}]"
                    )));
                }
            }
        }
        if literal {
            on.set(Flag::Comments, false);
            return Self::compile(translate(&fancy_regex::escape(pattern), on)?, pattern);
        }
        Self::compile(translate(pattern, on)?, pattern)
    }

    /// Compiles `pattern` to match whole texts, as Java's `Matcher.matches` does.
    ///
    /// # Errors
    ///
    /// Those of [`JavaRegex::new`].
    pub fn whole(pattern: &str) -> Result<Self, IndexError> {
        let translated = translate(pattern, Flags::default())?;
        Self::compile(format!("\\A(?:{translated})\\z"), pattern)
    }

    /// Compiles an expression that Edgewit wrote, in the syntax of `fancy-regex`.
    ///
    /// # Errors
    ///
    /// `illegal_argument_exception` when it does not compile.
    pub fn native(source: &str) -> Result<Self, IndexError> {
        Self::compile(source.to_owned(), source)
    }

    fn compile(source: String, shown: &str) -> Result<Self, IndexError> {
        let regex = Regex::new(&source).map_err(|error| {
            IndexError::illegal_argument(format!(
                "[{shown}] is not a regular expression Edgewit reads: {error}"
            ))
        })?;
        Ok(Self { source, regex })
    }

    /// How many groups the expression has.
    #[must_use]
    pub fn groups(&self) -> usize {
        self.regex.captures_len() - 1
    }

    /// The matches in `text`, from left to right. One that takes too many steps ends them.
    pub fn captures<'t>(&self, text: &'t str) -> impl Iterator<Item = Captures<'t, str>> {
        self.regex.captures_iter(text).map_while(Result::ok)
    }

    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        self.regex.is_match(text).unwrap_or(false)
    }

    /// Reads Java's replacement text for the matches of this expression.
    ///
    /// # Errors
    ///
    /// Those of [`Replacement::new`].
    pub fn replacement(&self, text: &str) -> Result<Replacement, IndexError> {
        Replacement::new(text, &self.regex)
    }

    /// Whether a group can hold text that the match does not, as in `(?=(.*))`.
    #[must_use]
    pub fn looks_around(&self) -> bool {
        ["(?=", "(?<="]
            .iter()
            .any(|group| self.source.contains(group))
    }

    /// The replacements of every match in `text`, until `budget` is spent.
    pub fn edits(&self, text: &str, replacement: &Replacement, budget: &mut Budget) -> Vec<Edit> {
        self.captures(text)
            .map_while(|captures| {
                let whole = captures.get(0)?;
                let mut with = String::new();
                replacement.write(&captures, &mut with);
                budget
                    .spend(with.len().saturating_mul(PLACED))
                    .then(|| Edit {
                        start: whole.start(),
                        end: whole.end(),
                        with,
                    })
            })
            .collect()
    }

    /// `text` with every match (or the first, without `all`) replaced, as Java's `Matcher` replaces it, until `budget` is
    /// spent.
    pub fn replace(
        &self,
        text: &str,
        replacement: &Replacement,
        all: bool,
        budget: &mut Budget,
    ) -> String {
        let mut out = String::new();
        let mut last = 0;
        for captures in self.captures(text).take(if all { usize::MAX } else { 1 }) {
            let Some(whole) = captures.get(0) else { break };
            out.push_str(&text[last..whole.start()]);
            let before = out.len();
            replacement.write(&captures, &mut out);
            last = whole.end();
            if !budget.spend(out.len() - before) {
                break;
            }
        }
        out.push_str(&text[last..]);
        out
    }
}

#[cfg(test)]
mod tests;
