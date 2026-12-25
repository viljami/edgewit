//! The words of a field on a shard, and how a suggestion splits its text into words.

use std::{borrow::Cow, cell::RefCell, collections::HashMap, sync::Mutex};

use tantivy::{
    DocSet, Searcher, SegmentReader, TERMINATED, Term,
    index::SegmentId,
    postings::Postings,
    schema::{Field, IndexRecordOption},
};

use crate::{
    analysis::{
        Analyzer, Token, filter::Filter, filter::shingle::Shingles, normalizer::Normalizer,
    },
    error::IndexError,
    fields,
    mapping::{FieldType, Seeks},
    search::{
        bm25::Stats,
        compile::Context,
        fuzzy::{keyword, terms},
        rescore::io,
    },
    stop::Pace,
};

/// The words of one `text` or `keyword` field on a shard. Their counts have deleted documents in them until segments
/// merge, as Lucene's have.
pub struct Words<'a> {
    searcher: &'a Searcher,
    field: Field,
    path: Cow<'a, str>,
    /// How many words the documents have in all, repeated ones too.
    pub total: u64,
    /// How many documents have a word.
    pub documents_with_any: u64,
    /// How often each word looked up is in the documents.
    seen: RefCell<HashMap<String, u64>>,
}

impl<'a> Words<'a> {
    /// The words of the field at `path`; `None` when it has none.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn of(ctx: &Context<'a>, path: &'a str) -> Result<Option<Self>, IndexError> {
        let searcher = ctx.searcher;
        let path = ctx.mappings.target(path);
        let (field, stats) = match fields::lookup(ctx.mappings, &path) {
            Some(FieldType::Text(_)) => (ctx.schema.text, Stats::collect(searcher, &path)),
            // As in Lucene, a field without an index has no words.
            Some(FieldType::Keyword) if ctx.mappings.is_indexed(&path) => {
                let field = ctx.schema.fields;
                let base = term(field, &path, "");
                let base = base.serialized_value_bytes();
                (
                    field,
                    keyword::stats(searcher, field, base, &path).map_err(io)?,
                )
            }
            _ => return Ok(None),
        };
        Ok((stats.sum_total_term_freq > 0).then(|| Self {
            searcher,
            field,
            path,
            total: stats.sum_total_term_freq,
            documents_with_any: stats.doc_count,
            seen: RefCell::default(),
        }))
    }

    /// How many documents the shard has.
    pub fn documents(&self) -> u64 {
        let segments = self.searcher.segment_readers().iter();
        segments.map(|segment| u64::from(segment.max_doc())).sum()
    }

    /// In how many documents `word` is.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn documents_with(&self, word: &str) -> Result<u64, IndexError> {
        let term = term(self.field, &self.path, word);
        self.searcher.doc_freq(&term).map_err(io)
    }

    /// How often `word` is in the documents.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn count(&self, word: &str) -> Result<u64, IndexError> {
        if let Some(count) = self.seen.borrow().get(word) {
            return Ok(*count);
        }
        let term = term(self.field, &self.path, word);
        let mut count = 0;
        let mut pace = Pace::default();
        for segment in self.searcher.segment_readers() {
            let index = segment.inverted_index(self.field).map_err(io)?;
            let postings = index.read_postings(&term, IndexRecordOption::WithFreqs);
            let Some(mut postings) = postings.map_err(|err| io(err.into()))? else {
                continue;
            };
            while postings.doc() != TERMINATED && !pace.late() {
                count += u64::from(postings.term_freq());
                postings.advance();
            }
        }
        self.seen.borrow_mut().insert(word.to_owned(), count);
        Ok(count)
    }

    /// How many different words there are. Lucene knows it of one segment only, and counts documents for more.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn different(&self) -> Result<u64, IndexError> {
        match self.searcher.segment_readers() {
            [segment] => Ok(self.of_segment(segment)?.different),
            _ => Ok(self.documents()),
        }
    }

    /// In how many documents each word is, summed.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn occurrences(&self) -> Result<u64, IndexError> {
        let segments = self.searcher.segment_readers().iter();
        segments
            .map(|segment| Ok(self.of_segment(segment)?.occurrences))
            .sum()
    }

    /// Counts the words of a segment, once for each segment and field.
    fn of_segment(&self, segment: &SegmentReader) -> Result<Counts, IndexError> {
        static CACHE: Mutex<Vec<((SegmentId, String), Counts)>> = Mutex::new(Vec::new());
        /// How many fields' counts are kept.
        const KEPT: usize = 256;
        let key = (segment.segment_id(), self.path.to_string());
        let lock = || {
            CACHE
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
        };
        if let Some((_, counts)) = lock().iter().find(|(of, _)| *of == key) {
            return Ok(*counts);
        }
        let base = term(self.field, &self.path, "");
        let base = base.serialized_value_bytes();
        let index = segment.inverted_index(self.field).map_err(io)?;
        let mut stream = index
            .terms()
            .range()
            .ge(base)
            .into_stream()
            .map_err(|err| io(err.into()))?;
        let (mut counts, mut pace) = (Counts::default(), Pace::default());
        while stream.advance() && stream.key().starts_with(base) {
            if pace.late() {
                return Ok(counts);
            }
            counts.different += 1;
            counts.occurrences += u64::from(stream.value().doc_freq);
        }
        let mut cache = lock();
        if cache.len() >= KEPT {
            cache.remove(0);
        }
        cache.push((key, counts));
        Ok(counts)
    }

    /// The words that `rule` lets be near `word`, in their order.
    ///
    /// # Errors
    ///
    /// Any tantivy failure.
    pub fn near(&self, word: &str, rule: terms::Rule) -> Result<Vec<terms::Expanded>, IndexError> {
        let base = term(self.field, &self.path, "");
        let base = base.serialized_value_bytes();
        terms::expand(
            self.searcher,
            terms::From::Terms(self.field, base),
            word,
            rule,
            None,
        )
        .map_err(io)
    }
}

/// The words of a field in one segment.
#[derive(Debug, Clone, Copy, Default)]
struct Counts {
    different: u64,
    /// In how many documents each is, summed.
    occurrences: u64,
}

fn term(field: Field, path: &str, word: &str) -> Term {
    let mut term = Term::from_field_json_path(field, path, true);
    term.append_type_and_str(word);
    term
}

/// How a text is split into words.
pub enum Reading<'a> {
    Analyzed(Analyzer),
    /// The whole text is one word.
    Normalized(&'a Normalizer),
}

impl<'a> Reading<'a> {
    /// How a text for the field at `path` is read: by the `named` analyzer, else as a search of the field reads it.
    ///
    /// # Errors
    ///
    /// OpenSearch's `illegal_argument_exception` for a field that is not mapped and an analyzer that is not defined.
    pub fn of(ctx: &Context<'a>, path: &str, named: Option<&str>) -> Result<Self, IndexError> {
        let field = match fields::lookup(ctx.mappings, path) {
            None | Some(FieldType::Object(_)) => {
                let reason = format!("no mapping found for field [{path}]");
                return Err(IndexError::illegal_argument(reason));
            }
            Some(field) => field,
        };
        if let Some(name) = named {
            return analyzer(ctx, name, "analyzer").map(Self::Analyzed);
        }
        if let FieldType::Text(text) = field {
            return Ok(Self::Analyzed(text.analyzer_of(Seeks::Words)));
        }
        if let Some(normalizer) = ctx.mappings.normalizer(&ctx.mappings.target(path)) {
            return Ok(Self::Normalized(normalizer));
        }
        analyzer(ctx, "keyword", "analyzer").map(Self::Analyzed)
    }

    /// # Errors
    ///
    /// Java's for a text that a filter cannot read.
    pub fn words(&self, text: &str) -> Result<Vec<Token>, IndexError> {
        Ok(match self {
            Self::Analyzed(analyzer) => {
                analyzer.check(text)?;
                analyzer.analyze(text)
            }
            Self::Normalized(normalizer) => vec![Token {
                text: normalizer.normalize(text),
                position: 0,
                start: 0,
                end: text.len(),
                kind: "word",
                ..Token::default()
            }],
        })
    }

    /// The filter that joins neighbouring words, if there is one.
    #[must_use]
    pub fn shingles(&self) -> Option<&Shingles> {
        let Self::Analyzed(analyzer) = self else {
            return None;
        };
        let filters = analyzer.chain().filters.iter();
        filters.into_iter().find_map(|filter| match &filter.part {
            Filter::Shingles(shingles) => Some(shingles),
            _ => None,
        })
    }
}

/// The analyzer `name`, which an error calls `what`.
///
/// # Errors
///
/// OpenSearch's `illegal_argument_exception` when the index has none of that name.
pub fn analyzer(ctx: &Context<'_>, name: &str, what: &str) -> Result<Analyzer, IndexError> {
    let found = ctx.mappings.analyzers.analyzer(name);
    found.ok_or_else(|| IndexError::illegal_argument(format!("{what} [{name}] doesn't exists")))
}
