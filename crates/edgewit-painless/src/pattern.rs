//! Java's regular expressions, run by a matcher that gives up on patterns that take too long.

use fancy_regex::{Regex, RegexBuilder};

use crate::fault::{Fault, thrown};

mod java;
mod letters;

/// How often a pattern may go back in a text before it is refused.
const STEPS: usize = 1_000_000;

/// A pattern and its flags, as `/pattern/flags` or `Pattern.compile` give them.
#[derive(Debug)]
pub struct Pattern {
    pub source: String,
    /// The letters of its flags, as they were given.
    pub flags: String,
    /// The pattern as it is searched for, and as it has to match a whole text.
    find: Regex,
    whole: Regex,
}

impl Pattern {
    /// Reads `source` with Java's `flags`, such as `i` and `m`.
    ///
    /// # Errors
    ///
    /// What is wrong with the pattern, and where, in letters.
    pub fn new(source: &str, flags: &str) -> Result<Self, String> {
        let (inline, _) = java::inline(source);
        let has = |flag| flags.contains(flag) || inline.contains(flag);
        let mut quoted = if flags.contains('l') {
            fancy_regex::escape(source).into_owned()
        } else {
            java::read(source, has('U'), has('m'), has('u') || has('U'))
        };
        let mut kept = flags.to_owned();
        if has('i')
            && !(has('u') || has('U'))
            && let Some(both) = letters::both_cases(&quoted)
        {
            quoted = both;
            kept = kept.replace('i', "");
        }
        kept.retain(|flag| "imsx".contains(flag));
        if has('x') {
            // The end of a comment.
            quoted.push('\n');
        }
        let open = if kept.is_empty() {
            "(?:".to_owned()
        } else {
            format!("(?{kept}:")
        };
        let read = |text: &str| {
            let mut builder = RegexBuilder::new(text);
            builder.backtrack_limit(STEPS);
            builder.build().map_err(|error| error.to_string())
        };
        Ok(Self {
            source: source.to_owned(),
            flags: flags.to_owned(),
            find: read(&format!("{open}{quoted})"))?,
            whole: read(&format!("\\A{open}{quoted})\\z"))?,
        })
    }

    /// Where the pattern and its groups are in `text`, from `start` on; the whole of it with `is_whole`.
    ///
    /// # Errors
    ///
    /// A pattern that takes too long.
    pub fn find(&self, text: &str, start: usize, is_whole: bool) -> Result<Option<Found>, Fault> {
        let regex = if is_whole { &self.whole } else { &self.find };
        let found = regex.captures_from_pos(text, start).map_err(too_long)?;
        Ok(found.map(|found| {
            let group = |at| {
                found
                    .get(at)
                    .map(|group: fancy_regex::Match<'_>| (group.start(), group.end()))
            };
            (0..found.len()).map(group).collect()
        }))
    }

    /// The group called `name`.
    #[must_use]
    pub fn group(&self, name: &str) -> Option<usize> {
        let mut names = self.find.capture_names();
        names.position(|group| group == Some(name))
    }

    #[must_use]
    pub fn groups(&self) -> usize {
        self.find.captures_len() - 1
    }
}

/// Where each group starts and ends, in bytes; the first is the whole.
pub type Found = Vec<Option<(usize, usize)>>;

fn too_long(_: fancy_regex::Error) -> Fault {
    let why = "[scripting] Regular expression considered too many characters";
    thrown("CircuitBreakingException", why)
}

/// Where a pattern is in a text.
#[derive(Debug)]
pub struct Matcher {
    pub pattern: std::sync::Arc<Pattern>,
    pub text: std::sync::Arc<str>,
    /// Where it looks next.
    pub next: usize,
    pub found: Option<Found>,
}
