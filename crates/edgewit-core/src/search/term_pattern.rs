//! `prefix`, `wildcard` (spec §5 M8, ADR 0011) and `regexp` (ADR 0079): the terms of a `keyword` or `text` field that
//! start with a prefix or match a pattern or a regular expression, scored with a constant `boost` unless `rewrite` says
//! otherwise ([`rewrite`]). The value is not analyzed: on `text` it matches the indexed tokens as they
//! are.
//! <https://docs.opensearch.org/3.10/query-dsl/term/prefix/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/wildcard/>
//! <https://docs.opensearch.org/3.10/query-dsl/term/regexp/>

use std::{collections::BTreeSet, sync::Arc};

use serde_json::Value;
use tantivy::{
    BitSet, DocId, Score, SegmentReader, TantivyError, Term,
    postings::TermInfo,
    query::{
        BitSetDocSet, ConstScoreQuery, ConstScorer, EmptyQuery, EnableScoring, Explanation,
        Query as TantivyQuery, Scorer, Weight,
    },
    schema::{Field, IndexRecordOption, Type},
};

use super::{
    column::{self, Columns, Ords, Test},
    compile::{Compiled, Context, shard_error},
    full_text::{flag, one_field},
    given, limits, lucene_regex, normalized, params,
    query::{Query, Range, boost, unsupported},
    refused::Refused,
    rewrite::{self, Method},
    runs, uncreated,
};
use crate::stop::Pace;
use crate::{
    error::IndexError,
    fields,
    json_tree::{self, Node},
    mapping::FieldType,
};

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
    /// How the terms it finds are scored: the boost alone unless given.
    pub rewrite: Option<Method>,
    pub boost: f32,
}

/// Parses `{"prefix": {"field": "val"}}`, `{"wildcard": {"field": {"value": "v*l", ...}}}` and their long forms.
///
/// # Errors
///
/// OpenSearch's errors for several fields, an unknown parameter or a missing value.
pub fn parse(kind: Kind, body: &Node) -> Result<Query, IndexError> {
    let name = kind.name();
    let field = one_field(name, body)?;
    let mut parsed = TermPattern {
        kind,
        field: field.name.clone(),
        value: String::new(),
        case_insensitive: false,
        rewrite: None,
        boost: 1.0,
    };
    let (mut value, mut bad_rewrite) = (None, None);
    match field.value.fields() {
        Some(params) => {
            for param in params {
                let node = &param.value;
                match (param.name.as_str(), kind) {
                    ("value", _) | ("wildcard", Kind::Wildcard) => {
                        value = pattern(kind, node)?;
                    }
                    ("boost", _) => parsed.boost = boost(name, node)?,
                    ("case_insensitive", _) => {
                        parsed.case_insensitive = flag(node)?;
                    }
                    ("rewrite", _) | ("flags", Kind::Regexp(_)) if node.to_value().is_null() => {}
                    ("rewrite", _) => match Method::parse(&params::text(node)?) {
                        Ok(method) => parsed.rewrite = Some(method),
                        Err(reason) => bad_rewrite = Some(reason),
                    },
                    ("flags", Kind::Regexp(_)) => {
                        let flags = lucene_regex::parse_flags(&params::text(node)?)
                            .map_err(|why| IndexError::illegal_argument(why).read_at(node.pos))?;
                        parsed.kind = Kind::Regexp(flags);
                    }
                    ("flags_value", Kind::Regexp(_)) => {
                        let flags: i32 = params::number(node)?;
                        parsed.kind = Kind::Regexp(flags.cast_unsigned());
                    }
                    ("max_determinized_states", Kind::Regexp(_)) => {
                        let states = given::int(node)?;
                        if states < 0 {
                            return Err(IndexError::illegal_argument(format!(
                                "[{name}] max_determinized_states cannot be negative but was [{states}]"
                            )));
                        }
                    }
                    ("_name", _) => {}
                    _ => return Err(unsupported(name, param)),
                }
            }
        }
        None => value = pattern(kind, &field.value)?,
    }
    parsed.value = value.ok_or_else(|| IndexError::illegal_argument("value cannot be null"))?;
    Ok(match bad_rewrite {
        Some(reason) => Refused::query(Some(&parsed.field), reason),
        None => Query::TermPattern(parsed),
    })
}

/// The value or pattern in `node`; `None` for a `null`, which `wildcard` does not take.
fn pattern(kind: Kind, node: &Node) -> Result<Option<String>, IndexError> {
    if node.kind == json_tree::Kind::Null && kind != Kind::Wildcard {
        return Ok(None);
    }
    params::text(node).map(Some)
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
    super::compile::access::check_words(ctx, &query.field, query.kind.name())?;
    if let Some(method) = each_term(ctx, query).filter(|method| !method.is_constant())
        && let Some(path) = starts::path(ctx, query)
    {
        return starts::compile(ctx, query, (&path, method));
    }
    let matcher = Matcher::new(&normalized::pattern(ctx.mappings, query))
        .map_err(|reason| uncreated::refused(ctx, reason))?;
    // A keyword's column can stand in for its postings when a pattern matches many documents.
    let has_column = field == ctx.schema.fields && !ctx.mappings.is_version(&query.field);
    let column = has_column.then(|| query.field.clone());
    let scan = TermScan::new(field, &query.field, matcher, column);
    if let Some(method) = each_term(ctx, query) {
        let found = scan.terms(ctx, method)?;
        if !method.is_constant() {
            let terms = found.into_iter().map(|term| (term, query.boost));
            return rewrite::scored(ctx, (field, &query.field), terms.collect(), method);
        }
    }
    Ok(Box::new(ConstScoreQuery::new(Box::new(scan), query.boost)))
}

/// The method of `query` when each term it finds is a clause of its own; `None` where a document scores the boost, however
/// many terms there are: by default, and where OpenSearch reads no terms.
fn each_term(ctx: &Context<'_>, query: &TermPattern) -> Option<Method> {
    let (mappings, path) = (ctx.mappings, query.field.as_str());
    let is_constant = fields::lookup(mappings, path)
        .is_some_and(|field| mappings.constant(field, path).is_some())
        || query.kind == Kind::Wildcard && mappings.is_version(path);
    let has_terms = mappings.is_indexed(path) && !mappings.is_wildcard(path) && !is_constant;
    query
        .rewrite
        .filter(|method| has_terms && method.sought().is_some())
}

/// The clauses that the terms of `query` are on a shard, as the text of each; `None` when it is one clause.
///
/// # Errors
///
/// Those of [`compile`].
pub fn clauses(ctx: &Context<'_>, query: &TermPattern) -> Result<Option<Vec<Term>>, IndexError> {
    let Some(method) = each_term(ctx, query) else {
        return Ok(None);
    };
    let field = match fields::lookup(ctx.mappings, &query.field) {
        Some(FieldType::Keyword) => ctx.schema.fields,
        Some(FieldType::Text(_)) => ctx.schema.text,
        _ => return Ok(None),
    };
    if runs::starting(ctx.mappings, query).is_some() || starts::path(ctx, query).is_some() {
        return Ok(None);
    }
    // One that is no pattern is refused when it is compiled.
    let Ok(matcher) = Matcher::new(&normalized::pattern(ctx.mappings, query)) else {
        return Ok(None);
    };
    TermScan::new(field, &query.field, matcher, None)
        .terms(ctx, method)
        .map(Some)
}

/// What finds the keywords that `query` looks for in a `keyword` field; `None` when only some of them count, or when it
/// has an error.
pub(super) fn matcher(ctx: &Context<'_>, query: &TermPattern) -> Option<Matcher> {
    super::compile::access::searched(ctx, &query.field).ok()?;
    if each_term(ctx, query).is_some() {
        return None;
    }
    Matcher::new(&normalized::pattern(ctx.mappings, query)).ok()
}

/// The words that `query` finds in a `text` field; `None` when they are more than `most`, or only some of them count, or
/// when it has an error.
pub(super) fn words(ctx: &Context<'_>, query: &TermPattern, most: usize) -> Option<Vec<String>> {
    if runs::starting(ctx.mappings, query).is_some() {
        return None;
    }
    let scan = TermScan::new(ctx.schema.text, &query.field, matcher(ctx, query)?, None);
    let terms = scan.within(ctx, most + 1).ok()?;
    let words = terms.iter().map(|term| term.get(scan.base.len()..));
    let words = words.map(|word| Some(std::str::from_utf8(word?).ok()?.to_owned()));
    (terms.len() <= most).then(|| words.collect())?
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

    /// The matching terms that `method` keeps, in order.
    fn terms(&self, ctx: &Context<'_>, method: Method) -> Result<Vec<Term>, IndexError> {
        let found = self.within(ctx, method.sought().unwrap_or(usize::MAX))?;
        method.check(found.len())?;
        let mut terms = Vec::with_capacity(found.len());
        for bytes in found {
            let mut term = Term::from_field_json_path(self.field, "", false);
            term.clear_with_type(Type::Json);
            term.append_bytes(&bytes);
            terms.push(term);
        }
        Ok(terms)
    }

    /// The first `most` of the matching terms, as the index has them.
    fn within(&self, ctx: &Context<'_>, most: usize) -> Result<BTreeSet<Vec<u8>>, IndexError> {
        let io = |error: TantivyError| shard_error(ctx, error.to_string());
        let mut found = BTreeSet::new();
        let mut pace = Pace::default();
        for reader in ctx.searcher.segment_readers() {
            let index = reader.inverted_index(self.field).map_err(io)?;
            let mut start = self.base.clone();
            start.extend_from_slice(self.matcher.first());
            let stream = index.terms().range().ge(&start).into_stream();
            let mut stream = stream.map_err(|error| io(error.into()))?;
            // Terms come in order, so no segment has a smaller one after its first `most`.
            let mut left = most;
            while left > 0 && !pace.late() && stream.advance() {
                let Some(term) = stream.key().strip_prefix(&self.base[..]) else {
                    break;
                };
                if self.matcher.is_past(term) {
                    break;
                }
                if self.matcher.matches_bytes(term) {
                    left -= 1;
                    found.insert(stream.key().to_vec());
                }
            }
            while found.len() > most {
                found.pop_last();
            }
        }
        Ok(found)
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
        let mut ords = Ords::default();
        let mut few = Vec::new();
        let mut matched = 0_usize;
        self.matcher.each(text, |keyword, ord| {
            ords.insert(ord);
            matched += 1;
            if matched <= FEW_TERMS {
                few.push(keyword.to_vec());
            }
        })?;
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
pub(super) mod starts;

pub use matcher::Matcher;

#[cfg(test)]
mod tests;
