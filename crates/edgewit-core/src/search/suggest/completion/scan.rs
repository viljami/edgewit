//! Finds the terms of a `completion` field in the term dictionary, and their documents.

use tantivy::{
    DocAddress, DocSet, SegmentReader, TERMINATED, Term,
    postings::TermInfo,
    schema::{Field, IndexRecordOption},
};

use super::{Best, Found, near::Near};
use crate::{
    completion::Entry,
    search::{compile::Context, fuzzy::automaton::After, lucene_regex::Regex},
    stop::Pace,
};

/// Which texts are found, by their words on one line.
pub enum Finds {
    /// Those that start with one of these.
    Starts(Vec<String>),
    /// Those that start with something like the prefix.
    Near(Near),
    /// Those whose start matches.
    Regex(Regex),
}

/// A search of one field of a shard.
pub struct Scan<'a> {
    ctx: &'a Context<'a>,
    field: Field,
    /// What the terms of the field start with.
    base: Vec<u8>,
    finds: &'a Finds,
}

impl<'a> Scan<'a> {
    pub fn of(ctx: &'a Context<'a>, path: &str, finds: &'a Finds) -> Self {
        let field = ctx.schema.fields;
        let mut base = Term::from_field_json_path(field, path, true);
        base.append_type_and_str("");
        Self {
            ctx,
            field,
            base: base.serialized_value_bytes().to_vec(),
            finds,
        }
    }

    /// Adds the texts of every segment to `best`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn run(&self, best: &mut Best) -> tantivy::Result<()> {
        let mut before = 0;
        for (ord, reader) in (0..).zip(self.ctx.searcher.segment_readers()) {
            let mut segment = Segment {
                reader,
                field: self.field,
                ord,
                before,
                pace: Pace::default(),
                best: &mut *best,
            };
            match self.finds {
                Finds::Starts(starts) => {
                    for start in starts {
                        self.starting(start, &mut segment, |entry| Some(score(entry.weight, 0)))?;
                    }
                }
                Finds::Regex(regex) => self.starting("", &mut segment, |entry| {
                    let found = regex.is_start(entry.form);
                    found.then(|| score(entry.weight, 0))
                })?,
                Finds::Near(near) => self.near(near, &mut segment)?,
            }
            before += u64::from(reader.max_doc());
        }
        Ok(())
    }

    /// Adds the terms that start with `start`, with their `scored`.
    fn starting(
        &self,
        start: &str,
        segment: &mut Segment<'_>,
        scored: impl Fn(&Entry<'_>) -> Option<f32>,
    ) -> tantivy::Result<()> {
        let index = segment.reader.inverted_index(self.field)?;
        let start = [&self.base[..], start.as_bytes()].concat();
        let after = After { start, word: None };
        let mut stream = index.terms().search(after).into_stream()?;
        while !segment.pace.late() && stream.advance() {
            if let Some(entry) = self.entry(stream.key())
                && let Some(score) = scored(&entry)
            {
                segment.add(&entry, score, stream.value())?;
            }
        }
        Ok(())
    }

    fn near(&self, near: &Near, segment: &mut Segment<'_>) -> tantivy::Result<()> {
        let index = segment.reader.inverted_index(self.field)?;
        let mut stream = index.terms().search(near.under(&self.base)).into_stream()?;
        while !segment.pace.late() && stream.advance() {
            if let Some(entry) = self.entry(stream.key())
                && let Some(same) = near.same(entry.form)
            {
                segment.add(&entry, score(entry.weight, same), stream.value())?;
            }
        }
        Ok(())
    }

    fn entry<'k>(&self, key: &'k [u8]) -> Option<Entry<'k>> {
        let term = std::str::from_utf8(key.get(self.base.len()..)?).ok()?;
        Entry::read(term)
    }
}

/// A segment that is read.
struct Segment<'a> {
    reader: &'a SegmentReader,
    field: Field,
    ord: u32,
    /// How many documents the segments before it have.
    before: u64,
    pace: Pace,
    best: &'a mut Best,
}

impl Segment<'_> {
    /// Adds the documents of a term.
    fn add(&mut self, entry: &Entry<'_>, score: f32, info: &TermInfo) -> tantivy::Result<()> {
        if !self.best.takes(score, entry.text) {
            self.best.leave_out();
            return Ok(());
        }
        let index = self.reader.inverted_index(self.field)?;
        let mut postings = index.read_postings_from_terminfo(info, IndexRecordOption::Basic)?;
        let mut doc = postings.doc();
        while doc != TERMINATED && !self.pace.late() {
            if !self.reader.is_deleted(doc) {
                let found = Found {
                    score,
                    text: entry.text.to_owned(),
                    address: DocAddress::new(self.ord, doc),
                    global: self.before + u64::from(doc),
                };
                if !self.best.add(found) {
                    break;
                }
            }
            doc = postings.advance();
        }
        Ok(())
    }
}

/// The score of a text of this `weight` that has the first `same` letters of the prefix, as Lucene's `CompletionScorer` has
/// it: 0 of either does not count.
fn score(weight: u32, same: usize) -> f32 {
    let (weight, same) = (
        float(weight),
        float(u32::try_from(same).unwrap_or(u32::MAX)),
    );
    if same <= 0.0 {
        weight
    } else if weight <= 0.0 {
        same
    } else {
        weight * same
    }
}

/// The nearest `f32`, as Java converts a number.
fn float(number: u32) -> f32 {
    let half = |part: u32| f32::from(u16::try_from(part).unwrap_or(u16::MAX));
    // Only the sum is rounded.
    half(number >> 16) * 65536.0 + half(number & 0xffff)
}
