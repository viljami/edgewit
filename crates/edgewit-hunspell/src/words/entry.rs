//! A line of a word list: `drink/RSG po:verb st:drank`.

use crate::{
    affixes::{Affixes, directives::Directives},
    case::units,
    error::Error,
    flags::{HIDDEN, SetId},
};

/// The characters that Lucene writes between the parts of a line. It drops them from what it reads.
const SEPARATORS: [char; 2] = ['\u{1F}', '\u{1E}'];

/// In the order of the fields: Lucene sorts the lines, in which a word without flags comes before the same with them.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Entry {
    pub word: String,
    /// What is after the `/`.
    pub flags: Option<String>,
    /// From the space or tab before the first field such as `po:noun`.
    pub description: String,
}

impl Entry {
    pub fn read(line: &str) -> Self {
        let (before, description) = line.split_at(description(line));
        let mut parts = vec![String::new()];
        let mut letters = before.char_indices();
        while let Some((at, letter)) = letters.next() {
            let part = parts.last_mut();
            match letter {
                // A backslash makes the next character an ordinary one, also a space that would end the word.
                '\\' if at + 1 < line.len() => {
                    let next = letters.next().map(|(_, next)| next);
                    if let Some(part) = part {
                        part.extend(next.or_else(|| description.chars().next()));
                    }
                }
                '/' if at > 0 => parts.push(String::new()),
                letter if SEPARATORS.contains(&letter) => {}
                letter => {
                    if let Some(part) = part {
                        part.push(letter);
                    }
                }
            }
        }
        let word = parts.remove(0);
        // Only the first separator is one. The others are among the flags.
        let flags = (!parts.is_empty()).then(|| parts.join("\u{1F}"));
        let description = description.replace(SEPARATORS, "");
        Self {
            word,
            flags,
            description,
        }
    }

    /// The entry with its word as [`Affixes::clean`] makes it; `None` when nothing is left of it.
    pub fn cleaned(mut self, affixes: &Affixes) -> Option<Self> {
        self.word = String::from_utf16_lossy(&affixes.clean(&units(&self.word)));
        (!self.word.is_empty()).then_some(self)
    }

    /// Whether the word is only another way to write one of the list.
    pub fn is_hidden(&self) -> bool {
        self.flags
            .as_deref()
            .is_some_and(|flags| flags.starts_with(HIDDEN))
    }

    pub fn flags(&self, affixes: &mut Affixes) -> Result<SetId, Error> {
        let flags = self.flags.as_deref().unwrap_or_default();
        let flags = flags.strip_prefix(HIDDEN).unwrap_or(flags).trim();
        let flags = if flags.is_empty() {
            Vec::new()
        } else {
            affixes.flags(flags)?
        };
        affixes.sets.add(flags)
    }

    /// The stem that the description names.
    pub fn stem(&self, directives: &Directives) -> Result<Option<String>, Error> {
        let description = directives.description(&self.description)?;
        let mut fields: Vec<&str> = description
            .split(is_space)
            .filter(|field| is_field(field) && !field.starts_with("ph:"))
            .collect();
        fields.sort_unstable();
        let Some(at) = fields.iter().position(|field| field.starts_with("st:")) else {
            return Ok(None);
        };
        // Lucene cuts one character less when there is a field before it.
        let cut = if at == 0 { 3 } else { 2 };
        Ok(Some(fields[at][cut..].to_owned()))
    }
}

/// Whether it is two letters, a colon and something.
fn is_field(text: &str) -> bool {
    let mut letters = text.chars();
    let mut letter = || letters.next().is_some_and(char::is_alphabetic);
    letter() && letter() && letters.next() == Some(':') && letters.next().is_some()
}

/// Where the description of `line` begins: at the first tab, or at a space before two letters and a colon.
fn description(line: &str) -> usize {
    let begins = |(at, letter): (usize, char)| match letter {
        '\t' => Some(at),
        ' ' if at > 0 => {
            let mut next = line[at + 1..].chars();
            let mut letter = || next.next().is_some_and(char::is_alphabetic);
            (letter() && letter() && next.next() == Some(':')).then_some(at)
        }
        _ => None,
    };
    line.char_indices().find_map(begins).unwrap_or(line.len())
}

/// Java's `Character.isWhitespace`, for which a space that does not break a line is none.
fn is_space(letter: char) -> bool {
    letter.is_whitespace() && !matches!(letter, '\u{85}' | '\u{A0}' | '\u{2007}' | '\u{202F}')
}
