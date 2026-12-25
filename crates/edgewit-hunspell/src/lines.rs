//! The lines of a file as Java reads them, and their words.

use crate::error::Error;

/// The lines of an affix file, one after the other.
pub struct Lines<'a> {
    rest: Option<&'a str>,
}

impl<'a> Lines<'a> {
    pub fn new(text: &'a str) -> Self {
        Self {
            rest: Some(text).filter(|text| !text.is_empty()),
        }
    }

    /// The next `count` lines, of `words` to `most` words each.
    pub fn rules(
        &mut self,
        count: i32,
        words: usize,
        most: usize,
    ) -> Result<Vec<Vec<&'a str>>, Error> {
        (0..count)
            .map(|_| {
                let line = self
                    .next()
                    .ok_or_else(|| Error::new("The file ends before its last rule"))?;
                split(line, words, most)
            })
            .collect()
    }
}

/// Lines end with `\n`, `\r` or both.
impl<'a> Iterator for Lines<'a> {
    type Item = &'a str;

    fn next(&mut self) -> Option<&'a str> {
        let text = self.rest?;
        let Some(end) = text.find(['\n', '\r']) else {
            self.rest = None;
            return Some(text);
        };
        let after = &text[end..];
        let after = after.strip_prefix("\r\n").unwrap_or(&after[1..]);
        self.rest = Some(after).filter(|text| !text.is_empty());
        Some(&text[..end])
    }
}

/// The words of `line`, which has at least `least`; after `most` there is nothing but a comment.
pub fn split(line: &str, least: usize, most: usize) -> Result<Vec<&str>, Error> {
    let words = words(line);
    let too_many = words.get(most).is_some_and(|word| !word.starts_with('#'));
    if words.len() < least || too_many {
        return Err(Error::syntax(line));
    }
    Ok(words)
}

/// The one word after the first of `line`.
pub fn argument(line: &str) -> Result<&str, Error> {
    split(line, 2, 2).map(|words| words[1])
}

/// The number after the first word of `line`.
pub fn number(line: &str) -> Result<i32, Error> {
    split(line, 2, usize::MAX).and_then(|words| integer(words[1]))
}

pub fn integer(text: &str) -> Result<i32, Error> {
    text.parse()
        .map_err(|_| Error::new(format!("For input string: \"{text}\"")))
}

/// Java's `split("\\s+")`: space before the first word makes an empty one.
pub fn words(line: &str) -> Vec<&str> {
    let mut words = Vec::new();
    if line.is_empty() || line.starts_with(is_space) {
        words.push("");
    }
    words.extend(line.split(is_space).filter(|word| !word.is_empty()));
    words
}

fn is_space(letter: char) -> bool {
    matches!(letter, ' ' | '\t'..='\r')
}
