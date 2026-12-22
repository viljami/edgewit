//! `prefix`, `wildcard` (spec §5 M8, ADR 0011) and `regexp` (ADR 0079): the terms of a `keyword` or `text` field that
//! start with a prefix or match a pattern or a regular expression, scored with a constant `boost`, as OpenSearch's
//! default `constant_score` rewrite does. The value is not analyzed: on `text` it matches the indexed tokens as they
//! are.
//! <https://docs.opensearch.org/3.10/query-dsl/term/prefix/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/wildcard/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/regexp/>

use std::sync::Arc;

use serde_json::Value;
use tantivy::{
    BitSet, DocId, Score, SegmentReader, Term,
    postings::TermInfo,
    query::{
        BitSetDocSet, ConstScoreQuery, ConstScorer, EmptyQuery, EnableScoring, Explanation,
        Query as TantivyQuery, Scorer, Weight,
    },
    schema::{Field, IndexRecordOption},
};

use super::{
    column::{self, Columns, Ords, Test},
    compile::{Compiled, Context, shard_error},
    full_text::{one_field, text},
    limits,
    lucene_regex::{self, Regex},
    query::{Query, boost, unsupported},
};
use crate::stop::Pace;
use crate::{error::IndexError, fields, json_tree::Node, mapping::FieldType};

/// Which of the three queries; a regular expression has its syntax flags ([`lucene_regex`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Prefix,
    Wildcard,
    Regexp(u32),
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Prefix => "prefix",
            Self::Wildcard => "wildcard",
            Self::Regexp(_) => "regexp",
        }
    }
}

/// A `prefix` or `wildcard` query.
#[derive(Debug, Clone, PartialEq)]
pub struct TermPattern {
    pub kind: Kind,
    pub field: String,
    /// The prefix, or the pattern: `*` any run of characters, `?` one, `\` makes the next one literal.
    pub value: String,
    pub case_insensitive: bool,
    pub boost: f32,
}

/// Parses `{"prefix": {"field": "val"}}`, `{"wildcard": {"field": {"value": "v*l", ...}}}` and their long forms.
///
/// # Errors
///
/// OpenSearch's errors for several fields, an unknown parameter or a missing value; Edgewit's own for a scoring
/// `rewrite`, which it does not have.
pub fn parse(kind: Kind, body: &Node) -> Result<Query, IndexError> {
    let name = kind.name();
    let field = one_field(name, body)?;
    let mut parsed = TermPattern {
        kind,
        field: field.name.clone(),
        value: String::new(),
        case_insensitive: false,
        boost: 1.0,
    };
    let mut value = None;
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let node = &param.value;
                match (param.name.as_str(), kind) {
                    ("value", _) | ("wildcard", Kind::Wildcard) => {
                        value = (!node.to_value().is_null()).then(|| text(node));
                    }
                    ("boost", _) => parsed.boost = boost(name, node)?,
                    ("case_insensitive", _) => {
                        parsed.case_insensitive = node.to_value() == Value::Bool(true);
                    }
                    ("rewrite", _) => rewrite(name, node)?,
                    ("flags", Kind::Regexp(_)) => {
                        let flags = lucene_regex::parse_flags(&text(node))
                            .map_err(IndexError::illegal_argument)?;
                        parsed.kind = Kind::Regexp(flags);
                    }
                    ("flags_value", Kind::Regexp(_)) => {
                        let flags = node
                            .to_value()
                            .as_u64()
                            .and_then(|flags| u32::try_from(flags).ok());
                        parsed.kind = Kind::Regexp(flags.unwrap_or(lucene_regex::ALL));
                    }
                    ("max_determinized_states", Kind::Regexp(_)) | ("_name", _) => {}
                    _ => return Err(unsupported(name, param)),
                }
            }
        }
        None => value = (!field.value.to_value().is_null()).then(|| text(&field.value)),
    }
    parsed.value = value.ok_or_else(|| IndexError::illegal_argument("value cannot be null"))?;
    Ok(Query::TermPattern(parsed))
}

/// The `rewrite` methods that score with a constant, which is all Edgewit does.
fn rewrite(query: &str, node: &Node) -> Result<(), IndexError> {
    match text(node).as_str() {
        "constant_score" | "constant_score_boolean" | "constant_score_blended" => Ok(()),
        other => Err(IndexError::parsing(
            format!("[{query}] query rewrite [{other}] is not supported by Edgewit"),
            node.pos,
        )),
    }
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` on a field that is neither `keyword` nor `text`, and for a regular expression
/// that is too long.
pub fn compile(ctx: &Context<'_>, query: &TermPattern) -> Result<Compiled, IndexError> {
    if let Kind::Regexp(_) = query.kind {
        limits::check_regex(ctx, &query.value, "Regexp Query request")?;
    }
    let field = match fields::lookup(ctx.mappings, &query.field) {
        None => return Ok(Box::new(EmptyQuery)),
        Some(FieldType::Keyword) => ctx.schema.fields,
        Some(FieldType::Text(_)) => ctx.schema.text,
        Some(other) => {
            return Err(shard_error(
                ctx,
                format!(
                    "Can only use {} queries on keyword and text fields - not on [{}] which is of type [{}]",
                    query.kind.name(),
                    query.field,
                    other.name()
                ),
            ));
        }
    };
    super::compile::access::searched(ctx, &query.field)?;
    let mut base = Term::from_field_json_path(field, &query.field, true);
    base.append_type_and_str("");
    let matcher = Matcher::new(query)
        .map_err(|reason| shard_error(ctx, format!("failed to create query: {reason}")))?;
    let scan = TermScan {
        field,
        base: base.serialized_value_bytes().to_vec(),
        matcher,
        // A keyword's column can stand in for its postings when a pattern matches many documents.
        column: (field == ctx.schema.fields).then(|| query.field.clone()),
    };
    Ok(Box::new(ConstScoreQuery::new(Box::new(scan), query.boost)))
}

/// One element of a wildcard pattern.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Piece {
    Char(char),
    One,
    Any,
}

/// What a term's text must look like.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Matcher {
    pieces: Vec<Piece>,
    /// A regular expression, which takes the place of the pieces.
    regex: Option<Regex>,
    case_insensitive: bool,
    /// The literal the pattern reduces to, when it is `*literal`, `*literal*` or `literal`, matched case-sensitively
    /// on bytes without the glob walk.
    shape: Option<(Shape, String)>,
}

/// A pattern simple enough for a byte comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Exact,
    Suffix,
    Contains,
}

impl Matcher {
    /// A prefix is a pattern that ends in `*`.
    ///
    /// # Errors
    ///
    /// Lucene's reason a regular expression does not parse.
    pub fn new(query: &TermPattern) -> Result<Self, String> {
        let fold = |c: char| {
            if query.case_insensitive {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            }
        };
        let mut pieces = Vec::new();
        let mut regex = None;
        match query.kind {
            Kind::Regexp(flags) => {
                regex = Some(Regex::new(&query.value, flags, query.case_insensitive)?);
            }
            Kind::Prefix => {
                pieces.extend(query.value.chars().map(|c| Piece::Char(fold(c))));
                pieces.push(Piece::Any);
            }
            Kind::Wildcard => {
                let mut chars = query.value.chars();
                while let Some(c) = chars.next() {
                    pieces.push(match c {
                        '*' => Piece::Any,
                        '?' => Piece::One,
                        '\\' => Piece::Char(fold(chars.next().unwrap_or('\\'))),
                        c => Piece::Char(fold(c)),
                    });
                }
            }
        }
        let shape = (!query.case_insensitive && regex.is_none())
            .then(|| shape(&pieces))
            .flatten();
        Ok(Self {
            pieces,
            regex,
            case_insensitive: query.case_insensitive,
            shape,
        })
    }

    /// The literal text every matching term starts with, to narrow the scan; none when case does not matter.
    fn literal_prefix(&self) -> String {
        if self.case_insensitive || self.regex.is_some() {
            return String::new();
        }
        self.pieces
            .iter()
            .map_while(|piece| match piece {
                Piece::Char(c) => Some(*c),
                _ => None,
            })
            .collect()
    }

    /// Whether the term `bytes` matches.
    fn matches_bytes(&self, bytes: &[u8]) -> bool {
        match &self.shape {
            Some((Shape::Exact, literal)) => bytes == literal.as_bytes(),
            Some((Shape::Suffix, literal)) => bytes.ends_with(literal.as_bytes()),
            Some((Shape::Contains, literal)) => {
                let literal = literal.as_bytes();
                literal.is_empty() || bytes.windows(literal.len()).any(|window| window == literal)
            }
            None => self.matches(&String::from_utf8_lossy(bytes)),
        }
    }

    /// Whether `text` matches the regular expression, or else by the greedy glob walk that backs up to the last `*`: no allocation, so the scan of
    /// a large term dictionary costs a few comparisons per term.
    #[must_use]
    pub fn matches(&self, text: &str) -> bool {
        if let Some(regex) = &self.regex {
            return regex.is_match(text);
        }
        let fold = |c: char| {
            if self.case_insensitive {
                c.to_lowercase().next().unwrap_or(c)
            } else {
                c
            }
        };
        let next = |at: usize| text.get(at..).and_then(|rest| rest.chars().next());
        let (mut piece, mut at) = (0, 0);
        // After a `*`: the piece after it, and where in the text it is tried next.
        let mut star: Option<(usize, usize)> = None;
        loop {
            match self.pieces.get(piece) {
                Some(Piece::Any) => {
                    piece += 1;
                    star = Some((piece, at));
                    continue;
                }
                Some(Piece::One) => {
                    if let Some(c) = next(at) {
                        piece += 1;
                        at += c.len_utf8();
                        continue;
                    }
                }
                Some(Piece::Char(want)) => {
                    if let Some(c) = next(at).filter(|c| fold(*c) == *want) {
                        piece += 1;
                        at += c.len_utf8();
                        continue;
                    }
                }
                None if at == text.len() => return true,
                None => {}
            }
            // A mismatch: the last `*` takes one more character, or nothing can match.
            let Some((after, from)) = star else {
                return false;
            };
            let Some(c) = next(from) else {
                return false;
            };
            star = Some((after, from + c.len_utf8()));
            piece = after;
            at = from + c.len_utf8();
        }
    }
}

/// The literal of a pattern that is `literal`, `*literal` or `*literal*`.
fn shape(pieces: &[Piece]) -> Option<(Shape, String)> {
    let literal = |pieces: &[Piece]| -> Option<String> {
        pieces
            .iter()
            .map(|piece| match piece {
                Piece::Char(c) => Some(*c),
                _ => None,
            })
            .collect()
    };
    match pieces {
        [Piece::Any, inner @ .., Piece::Any] => Some((Shape::Contains, literal(inner)?)),
        [Piece::Any, rest @ ..] => Some((Shape::Suffix, literal(rest)?)),
        all => Some((Shape::Exact, literal(all)?)),
    }
}

/// The documents holding a term of `field` under `base` (a JSON path and the string type) that `matcher` accepts.
#[derive(Debug, Clone)]
struct TermScan {
    field: Field,
    base: Vec<u8>,
    matcher: Matcher,
    /// The keyword's `_fields` path, when it has a column.
    column: Option<String>,
}

impl TantivyQuery for TermScan {
    fn weight(&self, _: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        Ok(Box::new(self.clone()))
    }
}

/// Patterns matching more than this share of a segment's documents walk the keyword column instead of reading
/// every matching term's postings: the walk stops with the collector, and costs a block read per 4096 documents.
const WALK_SHARE: u64 = 16;

/// Up to this many matching keywords, their postings are looked up to see how many documents they cover; more go
/// straight to the column walk.
const FEW_TERMS: usize = 64;

impl TermScan {
    /// The documents with a matching term: through the keyword column when the terms cover many documents, else
    /// as a bit set of their postings (terms share documents, so a set takes each once).
    fn docs(&self, reader: &SegmentReader) -> tantivy::Result<Box<dyn Scorer>> {
        if let Some(found) = self.by_column(reader)? {
            return Ok(found);
        }
        let index = reader.inverted_index(self.field)?;
        let mut start = self.base.clone();
        start.extend_from_slice(self.matcher.literal_prefix().as_bytes());
        let mut stream = index.terms().range().ge(&start).into_stream()?;
        let mut terms = Vec::new();
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            if !stream.key().starts_with(&start) {
                break;
            }
            if self.matcher.matches_bytes(&stream.key()[self.base.len()..]) {
                terms.push(stream.value().clone());
            }
        }
        self.postings(reader, &terms)
    }

    /// The documents of `terms`, as a bit set of their postings.
    fn postings(
        &self,
        reader: &SegmentReader,
        terms: &[TermInfo],
    ) -> tantivy::Result<Box<dyn Scorer>> {
        use tantivy::{DocSet, TERMINATED};
        let index = reader.inverted_index(self.field)?;
        let mut docs = BitSet::with_max_value(reader.max_doc());
        let mut pace = Pace::default();
        for info in terms {
            if pace.late() {
                break;
            }
            let mut postings = index.read_postings_from_terminfo(info, IndexRecordOption::Basic)?;
            let mut doc = postings.doc();
            while doc != TERMINATED && !pace.late() {
                docs.insert(doc);
                doc = postings.advance();
            }
        }
        Ok(Box::new(ConstScorer::new(BitSetDocSet::from(docs), 1.0)))
    }

    /// For a keyword with a column: its matching keywords found in the column's own dictionary, which streams far
    /// faster than the inverted index's, then either their postings, when they are few and cover few documents, or
    /// a lazy walk of the column; `None` without a column.
    fn by_column(&self, reader: &SegmentReader) -> tantivy::Result<Option<Box<dyn Scorer>>> {
        let Some(path) = &self.column else {
            return Ok(None);
        };
        let columns = Columns::open(reader, path)?;
        let Some(text) = columns.only_text() else {
            return Ok(None);
        };
        let prefix = self.matcher.literal_prefix();
        let mut stream = text
            .dictionary()
            .range()
            .ge(prefix.as_bytes())
            .into_stream()?;
        let mut ords = Ords::default();
        let mut few = Vec::new();
        let mut matched = 0_usize;
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            if !stream.key().starts_with(prefix.as_bytes()) {
                break;
            }
            if self.matcher.matches_bytes(stream.key()) {
                ords.insert(stream.term_ord());
                matched += 1;
                if matched <= FEW_TERMS {
                    few.push(stream.key().to_vec());
                }
            }
        }
        if matched <= FEW_TERMS {
            let index = reader.inverted_index(self.field)?;
            let mut terms = Vec::with_capacity(few.len());
            for keyword in few {
                let mut key = self.base.clone();
                key.extend_from_slice(&keyword);
                terms.extend(index.terms().get(&key)?);
            }
            let covered: u64 = terms.iter().map(|info| u64::from(info.doc_freq)).sum();
            if covered <= u64::from(reader.max_doc()) / WALK_SHARE {
                return self.postings(reader, &terms).map(Some);
            }
        }
        Ok(Some(column::scan(
            columns,
            Test::Ords(Arc::new(ords)),
            reader.max_doc(),
            1.0,
        )))
    }
}

impl Weight for TermScan {
    fn scorer(&self, reader: &SegmentReader, _: Score) -> tantivy::Result<Box<dyn Scorer>> {
        self.docs(reader)
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        use tantivy::DocSet;
        let mut scorer = self.docs(reader)?;
        if scorer.seek(doc) != doc {
            return Err(tantivy::TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        Ok(Explanation::new("term pattern", 1.0))
    }
}

#[cfg(test)]
mod tests;
