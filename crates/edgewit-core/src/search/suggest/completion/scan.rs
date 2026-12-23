//! Finds the terms of a `completion` field in the term dictionary, and their documents.

use tantivy::{
    DocAddress, DocSet, SegmentReader, TERMINATED, Term,
    postings::TermInfo,
    schema::{Field, IndexRecordOption},
};

use tantivy_fst::Automaton;

use super::{Best, Found, contexts::Wanted, near::Near};
use crate::{
    completion::{BETWEEN, Entry},
    search::{compile::Context, fuzzy::automaton::After, lucene_regex::Regex},
    stop::Pace,
};

/// Which texts are found, by their words on one line.
pub enum Finds {
    /// Those that start with one of these.
    Starts(Vec<String>),
    /// Those that start with something like the prefix.
    Near(Near),
    /// Those whose start matches. Behind a context, words may be read after a separator too, as Lucene has them.
    Regex(Regex, bool),
}

impl Finds {
    /// How many letters the words `form` have in common with a prefix that they are only near; `None` when they are not
    /// found.
    fn same(&self, form: &str) -> Option<usize> {
        let is_found = match self {
            Self::Starts(starts) => starts.iter().any(|start| form.starts_with(start.as_str())),
            Self::Near(near) => return near.same(form),
            Self::Regex(regex, separated) => {
                regex.is_start(form) || *separated && regex.is_start(&format!("{BETWEEN}{form}"))
            }
        };
        is_found.then_some(0)
    }
}

/// What the terms of a field are searched for.
pub struct Seeks {
    pub finds: Finds,
    /// For a field with contexts.
    pub contexts: Option<Wanted>,
}

impl Seeks {
    /// What `term` says, if it is one of the field's texts.
    pub fn read<'t>(&self, term: &'t str) -> Option<Entry<'t>> {
        Entry::read(term, self.contexts.is_some())
    }

    /// The score of `entry`; `None` when it is not found.
    pub fn score(&self, entry: &Entry<'_>) -> Option<f32> {
        let boost = match (&self.contexts, entry.context) {
            (Some(wanted), Some(context)) => wanted.boost(context)?,
            _ => 0,
        };
        let same = u32::try_from(self.finds.same(entry.form)?).unwrap_or(u32::MAX);
        Some(score(entry.weight, float(boost) + float(same)))
    }
}

/// A search of one field of a shard.
pub struct Scan<'a> {
    ctx: &'a Context<'a>,
    field: Field,
    /// What the terms of the field start with.
    base: Vec<u8>,
    seeks: &'a Seeks,
}

impl<'a> Scan<'a> {
    pub fn of(ctx: &'a Context<'a>, path: &str, seeks: &'a Seeks) -> Self {
        let field = ctx.schema.fields;
        let mut base = Term::from_field_json_path(field, path, true);
        base.append_type_and_str("");
        Self {
            ctx,
            field,
            base: base.serialized_value_bytes().to_vec(),
            seeks,
        }
    }

    /// Adds the texts of every segment to `best`.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn run(&self, best: &mut Best) -> tantivy::Result<()> {
        // What the terms to read start with, and whether the words follow.
        let starts: Vec<(Vec<u8>, bool)> = match &self.seeks.contexts {
            Some(wanted) => wanted
                .starts()
                .map(|(start, is_whole)| ([&self.base, start.as_bytes()].concat(), is_whole))
                .collect(),
            None => vec![(self.base.clone(), true)],
        };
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
            for (base, is_whole) in &starts {
                match &self.seeks.finds {
                    Finds::Starts(starts) if *is_whole => {
                        for start in starts {
                            let start = [base, start.as_bytes()].concat();
                            self.starting(start, &mut segment)?;
                        }
                    }
                    Finds::Near(near) if *is_whole => {
                        self.through(near.under(base), &mut segment)?;
                    }
                    _ => self.starting(base.clone(), &mut segment)?,
                }
            }
            before += u64::from(reader.max_doc());
        }
        Ok(())
    }

    /// Adds the texts whose terms start with `start`.
    fn starting(&self, start: Vec<u8>, segment: &mut Segment<'_>) -> tantivy::Result<()> {
        self.through(After { start, word: None }, segment)
    }

    /// Adds the texts whose terms `automaton` finds.
    fn through(
        &self,
        automaton: impl Automaton<State: Clone>,
        segment: &mut Segment<'_>,
    ) -> tantivy::Result<()> {
        let index = segment.reader.inverted_index(self.field)?;
        let mut stream = index.terms().search(automaton).into_stream()?;
        while !segment.pace.late() && stream.advance() {
            let term = stream.key().get(self.base.len()..).unwrap_or_default();
            if let Ok(term) = std::str::from_utf8(term)
                && let Some(entry) = self.seeks.read(term)
                && let Some(score) = self.seeks.score(&entry)
            {
                segment.add(&entry, score, stream.value())?;
            }
        }
        Ok(())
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

/// The score of a text of this `weight`, as Lucene's `CompletionScorer` has it: 0 of either does not count. `boost` is that
/// of the context and how many of the prefix's first letters the text has.
fn score(weight: u32, boost: f32) -> f32 {
    let weight = float(weight);
    if boost <= 0.0 {
        weight
    } else if weight <= 0.0 {
        boost
    } else {
        weight * boost
    }
}

/// The nearest `f32`, as Java converts a number.
fn float(number: u32) -> f32 {
    let half = |part: u32| f32::from(u16::try_from(part).unwrap_or(u16::MAX));
    // Only the sum is rounded.
    half(number >> 16) * 65536.0 + half(number & 0xffff)
}
