//! The word lists of a dictionary.

use crate::{
    affixes::Affixes,
    case::{self, Case, units},
    error::Error,
    flags::{HIDDEN, SetId},
    lines::Lines,
};
use entry::Entry;
use table::Table;

mod entry;
mod table;

/// What a line says about its word.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Form {
    pub flags: SetId,
    /// The number of the stem that the line gives the word, `st:`.
    pub stem: Option<u32>,
}

/// The words with their forms. A word can be on several lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Words {
    table: Table,
    /// The forms of all words, one word after the other.
    forms: Vec<Form>,
    stems: Vec<Vec<u16>>,
    /// How many letters the longest word or stem has.
    pub longest: usize,
}

impl Words {
    /// Reads the files `lists`, whose flags are added to the sets of `affixes`.
    pub fn read(lists: &[Vec<u8>], affixes: &mut Affixes) -> Result<Self, Error> {
        let mut entries = Vec::new();
        for list in lists {
            let text = affixes.charset.decode(list);
            // The first line is about how many there are.
            for line in Lines::new(&text).skip(1) {
                if line.is_empty() || line.starts_with(['#', '\t']) {
                    continue;
                }
                if let Some(entry) = Entry::read(line).cleaned(affixes) {
                    entries.extend(capitalized(&entry, affixes));
                    entries.push(entry);
                }
            }
        }
        // Lucene sorts the lines, with a separator before the flags or the description of a word.
        entries.sort_unstable();
        let mut words = Self {
            table: Table::with_capacity(entries.len()),
            forms: Vec::with_capacity(entries.len()),
            stems: Vec::new(),
            longest: 0,
        };
        for lines in entries.chunk_by(|one, next| one.word == next.word) {
            words.add(lines, affixes)?;
        }
        affixes.sets.finish();
        Ok(words)
    }

    /// Adds a word from all its `lines`.
    fn add(&mut self, lines: &[Entry], affixes: &mut Affixes) -> Result<(), Error> {
        let start = self.forms.len();
        let is_real = lines.iter().any(|line| !line.is_hidden());
        for line in lines {
            if is_real && line.is_hidden() {
                continue;
            }
            let form = Form {
                flags: line.flags(affixes)?,
                stem: self.stem(line, affixes)?,
            };
            self.forms.push(form);
        }
        if let Some(line) = lines.first() {
            let word = units(&line.word);
            self.longest = self.longest.max(word.len());
            self.table.insert(&word, start..self.forms.len())?;
        }
        Ok(())
    }

    /// The number of the stem that the description of a word gives it.
    fn stem(&mut self, line: &Entry, affixes: &Affixes) -> Result<Option<u32>, Error> {
        let Some(stem) = line.stem(&affixes.directives)? else {
            return Ok(None);
        };
        let number = u32::try_from(self.stems.len()).map_err(|_| Error::new("Too many stems"))?;
        let stem = units(&stem);
        self.longest = self.longest.max(stem.len());
        self.stems.push(stem);
        Ok(Some(number))
    }

    /// The forms of `word` as it is written.
    pub fn forms(&self, word: &[u16]) -> &[Form] {
        self.table
            .find(word)
            .map_or(&[], |place| &self.forms[place])
    }

    /// The stem that the line of `form` gives.
    pub fn given_stem(&self, form: Form) -> Option<&[u16]> {
        let stem = usize::try_from(form.stem?).ok()?;
        self.stems.get(stem).map(Vec::as_slice)
    }
}

/// A word such as `McDonald` or, with flags, `NATO` as it is in a text in capitals: `Mcdonald`, `Nato`.
fn capitalized(entry: &Entry, affixes: &Affixes) -> Option<Entry> {
    let word = units(&entry.word);
    let found = match Case::of(&word) {
        Case::Mixed => true,
        Case::Upper => entry.flags.is_some(),
        _ => false,
    };
    if !found {
        return None;
    }
    let (first, rest) = word.split_first()?;
    let folded: Vec<u16> = std::iter::once(case::upper(*first))
        .chain(rest.iter().map(|unit| affixes.fold(*unit)))
        .collect();
    let flags = entry.flags.as_deref().unwrap_or_default();
    Some(Entry {
        word: String::from_utf16_lossy(&folded),
        flags: Some(format!("{HIDDEN}{flags}")),
        description: entry.description.clone(),
    })
}
