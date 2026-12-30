//! `terms_set`: the documents that match as many of the terms as one of their fields, or a script, says.
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms-set/>
//! <https://github.com/apache/lucene/blob/releases/lucene/10.3.0/lucene/sandbox/src/java/org/apache/lucene/sandbox/search/CoveringQuery.java>

use edgewit_painless::value::Value as Given;
use serde_json::{Map, Value, json};
use tantivy::{
    DocId, Score, SegmentReader, TantivyError,
    query::{EmptyQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::{
    bm25::{Scored, f32_of},
    boolean::scores,
    column::{Columns, Num},
    compile::{self, Compiled, Context, shard_error},
    describe::describe,
    explain,
    function_score::leaf,
    limits,
    query::{self, Query, object, unsupported},
    scripted::{OnSegment, Scripted},
    uncreated,
};
use crate::{
    aggs::script::{DocScript, Val},
    error::{ErrorKind, IndexError},
    fields,
    json_tree::{Field, Kind, Node},
    mapping::FieldType,
    moment::Unit,
    painless::{self, Definition, For},
};

const NAME: &str = "terms_set";
/// The parameter with the number of terms, which every script has.
pub const NUM_TERMS: &str = "num_terms";

#[derive(Debug, Clone, PartialEq)]
pub struct TermsSet {
    pub field: String,
    pub values: Vec<Value>,
    pub needed: Needed,
    pub boost: f32,
}

/// How many of the terms a document needs.
#[derive(Debug, Clone, PartialEq)]
pub enum Needed {
    /// As many as the least number in this field.
    Field(String),
    /// As many as a script in painless gives.
    Script(Box<Definition>),
    /// As many as one in Lucene's expressions gives.
    Expression(Box<DocScript>),
    /// The query does not say, which fails on a shard.
    Unsaid,
}

impl TermsSet {
    /// A query for each term.
    pub fn terms(&self) -> impl Iterator<Item = Query> + '_ {
        self.values.iter().map(|value| Query::Term {
            field: self.field.clone(),
            value: value.clone(),
            boost: self.boost,
        })
    }

    /// The fields it reads.
    #[must_use]
    pub fn fields(&self) -> Vec<&str> {
        let mut fields = vec![self.field.as_str()];
        match &self.needed {
            Needed::Field(field) => fields.push(field),
            Needed::Expression(script) => {
                let read = script.fields.iter().chain(&script.asked);
                fields.extend(read.map(String::as_str));
            }
            // Nobody knows which fields the script reads.
            Needed::Script(_) | Needed::Unsaid => {}
        }
        fields
    }
}

/// Parses `{"terms_set": {"skills": {"terms": ["rust", "java"], "minimum_should_match_field": "needed"}}}`.
///
/// # Errors
///
/// OpenSearch's `parsing_exception` for an unknown parameter or a value of the wrong kind, `illegal_argument_exception`
/// for both a field and a script, and Edgewit's for an expression it does not run.
pub fn parse(body: &Node) -> Result<Query, IndexError> {
    let unknown =
        |token: &str, pos| IndexError::parsing(format!("[{NAME}] unknown token [{token}]"), pos);
    let found = object(NAME, body)?;
    let Some(field) = found.first() else {
        return Err(unknown("END_OBJECT", body.end));
    };
    let Some(params) = field.value.fields() else {
        return Err(unknown(field.value.token(), field.value.pos));
    };
    let (mut values, mut boost) = (Vec::new(), 1.0);
    let (mut needed, mut script) = (Needed::Unsaid, None);
    for param in params {
        match (param.name.as_str(), &param.value.kind) {
            ("terms", Kind::Array(items)) => values = self::values(param, items)?,
            ("minimum_should_match_script", Kind::Object(_)) => script = Some(param),
            (name, Kind::Null) => {
                let reason = format!("[{NAME}] unknown token [VALUE_NULL] after [{name}]");
                return Err(IndexError::parsing(reason, param.value.pos));
            }
            (_, Kind::Array(_) | Kind::Object(_)) => return Err(unsupported(NAME, param)),
            ("minimum_should_match_field", _) => needed = Needed::Field(param.value.as_text()),
            ("boost", _) => boost = query::boost(NAME, &param.value)?,
            ("_name", _) => {}
            _ => return Err(unsupported(NAME, param)),
        }
    }
    if let Some(second) = found.get(1) {
        return Err(unknown("FIELD_NAME", second.pos));
    }
    if let Some(script) = script {
        if needed != Needed::Unsaid {
            return Err(IndexError::illegal_argument(
                "A field has already been specified. Cannot specify both a field and script",
            ));
        }
        let terms = Val::Int(i64::try_from(values.len()).unwrap_or(i64::MAX));
        needed = self::script(script, terms)?;
    }
    Ok(Query::TermsSet(TermsSet {
        field: field.name.clone(),
        values,
        needed,
        boost,
    }))
}

fn values(param: &Field, items: &[Node]) -> Result<Vec<Value>, IndexError> {
    let value = |item: &Node| match item.kind {
        Kind::Null => Err(IndexError::parsing(
            "No value specified for terms query",
            item.pos,
        )),
        Kind::Array(_) => Err(IndexError::parsing(
            format!("[{NAME}] unknown token [END_ARRAY] after [terms]"),
            param.value.end,
        )),
        _ => Ok(item.to_value()),
    };
    items.iter().map(value).collect()
}

fn script(param: &Field, terms: Val) -> Result<Needed, IndexError> {
    let script = painless::read(&param.value).map_err(|why| *why.error)?;
    if script.lang == "expression" {
        let script = DocScript::parse(NAME, &param.value, (NUM_TERMS, terms))?;
        return Ok(Needed::Expression(Box::new(script)));
    }
    Ok(Needed::Script(Box::new(script)))
}

/// `query` on a shard.
///
/// # Errors
///
/// OpenSearch's `query_shard_exception` without a number of terms, for a field that is missing or holds no numbers, and
/// for a term that the field cannot hold.
pub fn compile(ctx: &Context<'_>, query: &TermsSet) -> Result<Compiled, IndexError> {
    if query.values.is_empty() {
        return Ok(Box::new(EmptyQuery));
    }
    limits::check_clauses(ctx, query.values.len())?;
    let terms = query.terms().map(|term| compile::compile(&term, ctx));
    Ok(Box::new(Covering {
        terms: terms.collect::<Result<_, _>>()?,
        shown: query
            .terms()
            .map(|term| describe(&term, ctx.mappings))
            .collect(),
        minimum: minimum(ctx, query)?,
    }))
}

fn minimum(ctx: &Context<'_>, query: &TermsSet) -> Result<Minimum, IndexError> {
    match &query.needed {
        Needed::Field(field) => {
            let read = on_shard(ctx, field, || {
                shard_error(
                    ctx,
                    format!("failed to find minimum_should_match field [{field}]"),
                )
            })?;
            Ok(Minimum::Field(read))
        }
        Needed::Script(script) => {
            let script = script.with(NUM_TERMS, query.values.len());
            let ready = Scripted::on(ctx, &script, For::TermsSet);
            Ok(Minimum::Script(
                ready.map_err(|why| uncreated::by(ctx, why))?,
            ))
        }
        Needed::Expression(script) => {
            let asked = script.asked.iter().filter(|field| {
                let kind = fields::lookup(ctx.mappings, field);
                !matches!(kind, None | Some(FieldType::Object(_)))
            });
            let fields = script.fields.iter().chain(asked).map(|field| {
                on_shard(ctx, field, || {
                    let reason = format!("No field found for [{field}] in mapping");
                    let cause = (ErrorKind::IllegalArgumentException, reason.as_str());
                    IndexError::script(&script.script, cause)
                })
            });
            Ok(Minimum::Expression(
                script.clone(),
                fields.collect::<Result<_, _>>()?,
            ))
        }
        Needed::Unsaid => {
            let reason = "No minimum should match has been specified";
            Err(uncreated::state(ctx, reason))
        }
    }
}

/// How the numbers of `field` are read, or the error `missing`.
fn on_shard(
    ctx: &Context<'_>,
    field: &str,
    missing: impl Fn() -> IndexError,
) -> Result<OnShard, IndexError> {
    let kind = match fields::lookup(ctx.mappings, field) {
        None | Some(FieldType::Object(_)) => return Err(missing()),
        Some(kind) => kind,
    };
    leaf::numeric(ctx, field)?;
    Ok(OnShard {
        name: field.to_owned(),
        path: ctx.column(&ctx.mappings.target(field)).to_owned(),
        dates: Unit::of(kind),
    })
}

/// A field of numbers on a shard.
#[derive(Debug, Clone)]
struct OnShard {
    name: String,
    path: String,
    dates: Option<Unit>,
}

#[derive(Debug, Clone)]
enum Minimum {
    Field(OnShard),
    Script(Scripted),
    Expression(Box<DocScript>, Vec<OnShard>),
}

struct Covering {
    terms: Vec<Compiled>,
    /// How Lucene shows each term.
    shown: Vec<String>,
    minimum: Minimum,
}

impl Clone for Covering {
    fn clone(&self) -> Self {
        Self {
            terms: self.terms.iter().map(|term| term.box_clone()).collect(),
            shown: self.shown.clone(),
            minimum: self.minimum.clone(),
        }
    }
}

impl std::fmt::Debug for Covering {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Covering")
            .field("terms", &self.terms.len())
            .field("shown", &self.shown)
            .field("minimum", &self.minimum)
            .finish()
    }
}

impl TantivyQuery for Covering {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let terms = self.terms.iter().map(|term| term.weight(scoring));
        Ok(Box::new(CoveringWeight {
            terms: terms.collect::<tantivy::Result<_>>()?,
            shown: self.shown.clone(),
            minimum: self.minimum.clone(),
        }))
    }
}

struct CoveringWeight {
    terms: Vec<Box<dyn Weight>>,
    shown: Vec<String>,
    minimum: Minimum,
}

impl CoveringWeight {
    fn score_segment(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Scored> {
        let mut found = Vec::new();
        for term in &self.terms {
            found.extend(scores(term.as_ref(), reader, boost)?);
        }
        found.sort_by_key(|(doc, _)| *doc);
        let minimum = self.minimum.open(reader)?;
        let mut docs = Vec::new();
        for of_doc in found.chunk_by(|(one, _), (other, _)| one == other) {
            let doc = of_doc[0].0;
            let matches = i64::try_from(of_doc.len()).unwrap_or(i64::MAX);
            if minimum.of(doc)?.is_some_and(|needed| needed <= matches) {
                let sum: f64 = of_doc.iter().map(|(_, score)| f64::from(*score)).sum();
                docs.push((doc, f32_of(sum)));
            }
        }
        Ok(Scored::new(docs))
    }
}

impl Weight for CoveringWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(self.score_segment(reader, boost)?))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let needed = self.minimum.open(reader)?.of(doc)?;
        let (mut details, mut matches, mut sum) = (Vec::new(), 0_i64, 0.0);
        for (term, shown) in self.terms.iter().zip(&self.shown) {
            let mut scorer = term.scorer(reader, 1.0)?;
            details.push(
                if scorer.doc() == doc || scorer.doc() < doc && scorer.seek(doc) == doc {
                    let detail = term.explain(reader, doc)?;
                    matches += 1;
                    sum += f64::from(detail.value());
                    if explain::tree(&detail)["details"] == json!([]) {
                        Explanation::new_with_string(shown.clone(), detail.value())
                    } else {
                        detail
                    }
                } else {
                    Explanation::new("no matching term", 0.0)
                },
            );
        }
        let Some(needed) = needed.filter(|needed| *needed <= matches) else {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        };
        let what = format!("{matches} matches for {needed} required matches, sum of:");
        let mut explanation = Explanation::new_with_string(what, f32_of(sum));
        for detail in details {
            explanation.add_detail(detail);
        }
        Ok(explanation)
    }
}

/// [`Minimum`] on a segment.
enum Open<'a> {
    Field(Box<Columns>),
    Script(Box<OnSegment>),
    Expression(&'a DocScript, Vec<(&'a str, Columns)>),
}

impl Minimum {
    fn open(&self, reader: &SegmentReader) -> tantivy::Result<Open<'_>> {
        let open = |field: &OnShard| Columns::in_millis(reader, &field.path, field.dates);
        Ok(match self {
            Self::Field(field) => Open::Field(Box::new(open(field)?)),
            Self::Script(script) => Open::Script(Box::new(script.on_documents(reader))),
            Self::Expression(script, fields) => {
                let fields = fields
                    .iter()
                    .map(|field| Ok((field.name.as_str(), open(field)?)));
                Open::Expression(script, fields.collect::<tantivy::Result<_>>()?)
            }
        })
    }
}

impl Open<'_> {
    /// How many terms `doc` needs, 1 at least; `None` when nothing says so, and then it does not match.
    fn of(&self, doc: DocId) -> tantivy::Result<Option<i64>> {
        let needed = match self {
            Self::Field(columns) => numbers(columns, doc).first().copied().map(Num::as_i64),
            Self::Script(script) => match script.run(doc, 0.0)? {
                Given::Double(needed) => Some(Num::Float(needed).as_i64()),
                Given::Float(needed) => Some(Num::Float(needed.into()).as_i64()),
                needed => needed.as_long(),
            },
            Self::Expression(script, fields) => {
                let fields = fields.iter().map(|(name, columns)| {
                    let values = numbers(columns, doc).into_iter().map(shown).collect();
                    ((*name).to_owned(), Value::Array(values))
                });
                let doc = Value::Object(fields.collect::<Map<_, _>>());
                let stopped = |cause: (ErrorKind, &str)| IndexError::script(&script.script, cause);
                match script
                    .run(&doc)
                    .map_err(|failure| stopped(failure.cause()))?
                {
                    Val::Null => None,
                    Val::Int(needed) => Some(needed),
                    Val::Num(needed) => Some(Num::Float(needed).as_i64()),
                    Val::Bool(_) | Val::Text(_) | Val::Whole => {
                        let cause = "the script gives no number";
                        return Err(stopped((ErrorKind::ClassCastException, cause)).into());
                    }
                }
            }
        };
        Ok(needed.map(|needed| needed.max(1)))
    }
}

/// The numbers of `doc` from the least, a boolean as 0 or 1.
fn numbers(columns: &Columns, doc: DocId) -> Vec<Num> {
    let flags = columns.bools(doc).map(|flag| Num::Int(i64::from(flag)));
    let mut all: Vec<Num> = columns.numbers(doc).chain(flags).collect();
    all.sort_by(|a, b| a.compare(*b));
    all
}

fn shown(number: Num) -> Value {
    match number {
        Num::Int(n) => n.into(),
        Num::Big(n) => n.into(),
        Num::Float(n) => n.into(),
    }
}

#[cfg(test)]
mod tests;
