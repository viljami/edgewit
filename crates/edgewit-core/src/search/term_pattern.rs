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
    full_text::{flag, one_field, text},
    limits, lucene_regex, normalized,
    query::{Query, Range, boost, unsupported},
    runs,
};
use crate::stop::Pace;
use crate::{error::IndexError, fields, json_tree::Node, mapping::FieldType};

/// Which query; a regular expression has its syntax flags ([`lucene_regex`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Kind {
    /// A `term` with `case_insensitive`.
    Term,
    Prefix,
    Wildcard,
    Regexp(u32),
}

impl TermPattern {
    /// Whether it is a `term`, and no pattern.
    #[must_use]
    pub fn is_term(&self) -> bool {
        self.kind == Kind::Term
    }
}

impl Kind {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Term => "term",
            Self::Prefix => "prefix",
            Self::Wildcard => "wildcard",
            Self::Regexp(_) => "regexp",
        }
    }
}

/// A `prefix`, `wildcard` or `regexp` query, or a `term` that ignores case.
#[derive(Debug, Clone, PartialEq)]
pub struct TermPattern {
    pub kind: Kind,
    pub field: String,
    /// The term, the prefix, or the pattern: `*` any run of characters, `?` one, `\` makes the next one literal.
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
                        parsed.case_insensitive = flag(node)?;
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
    if let Some(start) = runs::starting(ctx.mappings, query) {
        return super::compile::compile(&start, ctx);
    }
    let field = match fields::lookup(ctx.mappings, &query.field) {
        None => return Ok(Box::new(EmptyQuery)),
        Some(FieldType::Keyword) => ctx.schema.fields,
        Some(FieldType::Text(_)) => ctx.schema.text,
        Some(FieldType::Object(_)) if query.kind == Kind::Term => return Ok(Box::new(EmptyQuery)),
        Some(FieldType::Boolean) if query.kind == Kind::Term => {
            let value = Value::String(query.value.clone());
            let term = super::compile::term(ctx, &query.field, &value, 1.0)?;
            return Ok(Box::new(ConstScoreQuery::new(term, query.boost)));
        }
        Some(other) if query.kind == Kind::Term => {
            return Err(shard_error(
                ctx,
                format!(
                    "[{}] field which is of type [{}], does not support case insensitive term queries",
                    query.field,
                    other.name()
                ),
            ));
        }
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
    let matcher = Matcher::new(&normalized::pattern(ctx.mappings, query))
        .map_err(|reason| shard_error(ctx, format!("failed to create query: {reason}")))?;
    // A keyword's column can stand in for its postings when a pattern matches many documents.
    let column = (field == ctx.schema.fields).then(|| query.field.clone());
    let scan = TermScan::new(field, &query.field, matcher, column);
    Ok(Box::new(ConstScoreQuery::new(Box::new(scan), query.boost)))
}

/// The documents with a term of the field at `path` that starts with `prefix`.
#[must_use]
pub fn starting(ctx: &Context<'_>, path: &str, prefix: &str) -> Compiled {
    let matcher = Matcher::starting(prefix);
    Box::new(TermScan::new(ctx.schema.fields, path, matcher, None))
}

/// `range`, a range of tokens of a `text` field.
#[must_use]
pub fn between(ctx: &Context<'_>, range: &Range) -> Compiled {
    let (lower, upper) = range.texts();
    let matcher = Matcher::between(lower, upper);
    let scan = TermScan::new(ctx.schema.text, &range.field, matcher, None);
    Box::new(ConstScoreQuery::new(Box::new(scan), range.boost))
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
    fn new(field: Field, path: &str, matcher: Matcher, column: Option<String>) -> Self {
        let mut base = Term::from_field_json_path(field, path, true);
        base.append_type_and_str("");
        Self {
            field,
            base: base.serialized_value_bytes().to_vec(),
            matcher,
            column,
        }
    }

    /// The documents with a matching term: through the keyword column when the terms cover many documents, else
    /// as a bit set of their postings (terms share documents, so a set takes each once).
    fn docs(&self, reader: &SegmentReader) -> tantivy::Result<Box<dyn Scorer>> {
        if let Some(found) = self.by_column(reader)? {
            return Ok(found);
        }
        let index = reader.inverted_index(self.field)?;
        let mut start = self.base.clone();
        start.extend_from_slice(self.matcher.first());
        let mut stream = index.terms().range().ge(&start).into_stream()?;
        let mut terms = Vec::new();
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            let Some(term) = stream.key().strip_prefix(&self.base[..]) else {
                break;
            };
            if self.matcher.is_past(term) {
                break;
            }
            if self.matcher.matches_bytes(term) {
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
        let first = self.matcher.first();
        let mut stream = text.dictionary().range().ge(first).into_stream()?;
        let mut ords = Ords::default();
        let mut few = Vec::new();
        let mut matched = 0_usize;
        let mut pace = Pace::default();
        while !pace.late() && stream.advance() {
            if self.matcher.is_past(stream.key()) {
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
            // A field without terms has its keywords in the column alone.
            let has_terms = terms.len() == matched;
            let covered: u64 = terms.iter().map(|info| u64::from(info.doc_freq)).sum();
            if has_terms && covered <= u64::from(reader.max_doc()) / WALK_SHARE {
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

mod matcher;

pub use matcher::Matcher;

#[cfg(test)]
mod tests;
