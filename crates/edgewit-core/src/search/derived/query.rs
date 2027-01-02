//! A query on a derived field: for each document the values of the field go into an index in memory, on which the query runs
//! as on any other.

use std::{collections::HashMap, sync::Arc};

use serde_json::{Map, Value, json};
use tantivy::{
    DocId, DocSet, Score, SegmentReader, TERMINATED, TantivyError,
    query::{EmptyQuery, EnableScoring, Explanation, Query as TantivyQuery, Scorer, Weight},
};

use super::{OnShard, find};
use crate::{
    error::{ErrorKind, IndexError},
    fields,
    mapping::{FieldType, Mappings, Properties, derived::Derived},
    search::{
        boolean::lazy::{Judge, Postponed},
        compile::{self, Compiled, Context},
        describe::{boosted, describe},
        explain::told,
        query::Query,
        showing::Showing,
        uncreated,
    },
};

mod reading;

use reading::Reading;

/// The error for a query on a field of the type `object`, of which OpenSearch asks only the values inside.
pub(super) fn on_object() -> IndexError {
    IndexError::of(
        ErrorKind::Exception,
        "Cannot create IndexableField to execute queries on object derived field",
    )
}

/// `query` on a shard, if it is one on a derived field.
///
/// # Errors
///
/// OpenSearch's for a query that no derived field has, for a value that the type of the field does not take, and for a script
/// that cannot be made ready.
pub fn compile(ctx: &Context<'_>, query: &Query) -> Result<Option<Compiled>, IndexError> {
    let Some(path) = of(query).filter(|path| super::is_one(ctx.mappings, path)) else {
        return Ok(None);
    };
    if let Query::Intervals(_) = query {
        return Err(uncreated::refused(
            ctx,
            format!(
                "Can only use interval queries on text fields - not on [{path}] which is of type [derived]"
            ),
        ));
    }
    let Some(field) = OnShard::of(ctx, path)? else {
        return Ok(Some(Box::new(EmptyQuery)));
    };
    let mappings = alone(ctx.mappings, path, &field.kind);
    let (inner, boost) = unboosted(query);
    let asked = Asked {
        shown: shown(&inner, &mappings),
        scoring: match (&inner, prefilter(ctx, &field.derived, &inner)?) {
            (_, Some(filter)) => Scoring::None(Arc::from(filter)),
            (Query::Match(_), None) => Scoring::Words,
            _ => Scoring::Same,
        },
        field,
        query: inner,
        mappings,
        boost,
    };
    // What is wrong with the query shows without a document, too.
    asked.found(&[]).map_err(|why| {
        if why.kind == ErrorKind::QueryShardException {
            why
        } else {
            uncreated::by(ctx, why)
        }
    })?;
    let compiled = Box::new(OnField(Arc::new(asked)));
    Ok(Some(told::named(ctx, query, compiled)))
}

/// The error for a span query on the word `value` of the derived field `path`, which has no places of words.
///
/// # Errors
///
/// Those of [`compile`], which come first.
pub fn no_word(ctx: &Context<'_>, path: &str, value: &Value) -> Result<IndexError, IndexError> {
    let query = Query::Term {
        field: path.to_owned(),
        value: value.clone(),
        boost: 1.0,
    };
    compile(ctx, &query)?;
    let shown = describe(&query, ctx.mappings);
    Ok(uncreated::refused(
        ctx,
        format!(
            "Cannot extract a term from a query of type class org.opensearch.index.query.DerivedFieldQuery: {shown}"
        ),
    ))
}

/// `query` as Lucene shows it, if it is one on a derived field.
#[must_use]
pub fn describe_one(query: &Query, mappings: &Mappings) -> Option<String> {
    let path = of(query)?;
    let (field, inner) = find(mappings, path)?;
    let kind = match inner {
        None => field.kind.as_str(),
        Some(inner) => field.properties.as_ref()?.get(inner)?,
    };
    let kind = crate::mapping::derived::type_named(kind).ok()?;
    let (inner, boost) = unboosted(query);
    let shown = shown(&inner, &alone(mappings, path, &kind));
    Some(boosted(shown, boost))
}

fn shown(query: &Query, mappings: &Mappings) -> String {
    format!(
        "DerivedFieldQuery (Query: [ {}])",
        describe(query, mappings)
    )
}

/// The field that `query` asks for, if it asks for one.
fn of(query: &Query) -> Option<&str> {
    Some(match query {
        Query::Term { field, .. }
        | Query::Terms { field, .. }
        | Query::Exists { field, .. }
        | Query::Showing(Showing { field, .. })
        | Query::Geo { field, .. } => field,
        Query::Range(query) => &query.field,
        Query::Shape(query) => &query.field,
        Query::DistanceFeature(query) => &query.field,
        Query::Match(query) => &query.field,
        Query::MatchPhrase(query) => &query.field,
        Query::PhrasePrefix(query) => &query.field,
        Query::Places(query) => &query.field,
        Query::Spans(query) => &query.field,
        Query::Intervals(query) => &query.field,
        Query::TermPattern(query) => &query.field,
        Query::Fuzzy(query) => match &*query.fields {
            [(field, _)] => field,
            _ => return None,
        },
        _ => return None,
    })
}

/// `query` with a boost of 1, and its own.
fn unboosted(query: &Query) -> (Query, f32) {
    let mut query = query.clone();
    let boost = match &mut query {
        Query::Term { boost, .. }
        | Query::Terms { boost, .. }
        | Query::Exists { boost, .. }
        | Query::Geo { boost, .. } => boost,
        Query::Range(query) => &mut query.boost,
        Query::Shape(query) => &mut query.boost,
        Query::DistanceFeature(query) => &mut query.boost,
        Query::Match(query) => &mut query.boost,
        Query::MatchPhrase(query) => &mut query.boost,
        Query::PhrasePrefix(query) => &mut query.boost,
        Query::Places(query) => &mut query.boost,
        Query::Spans(query) => &mut query.boost,
        Query::TermPattern(query) => &mut query.boost,
        Query::Fuzzy(query) => &mut query.boost,
        _ => return (query, 1.0),
    };
    let own = std::mem::replace(boost, 1.0);
    (query, own)
}

/// The mappings of an index that has nothing but the field at `path`, whose words all weigh the same.
fn alone(mappings: &Mappings, path: &str, kind: &FieldType) -> Mappings {
    let mut parts = path.rsplit('.');
    let mut name = parts.next().unwrap_or_default();
    let mut field = kind.clone();
    for parent in parts {
        field = FieldType::Object(Properties::from([(name.to_owned(), field)]));
        name = parent;
    }
    let mut alone = Mappings {
        properties: Properties::from([(name.to_owned(), field)]),
        analyzers: Arc::clone(&mappings.analyzers),
        ..Mappings::default()
    };
    if let FieldType::Text(_) = kind {
        let weighing = Map::from_iter([("similarity".to_owned(), json!("boolean"))]);
        alone.options.insert(path.to_owned(), weighing);
    }
    // A `text` without an analyzer of its own has that of the index, which is there.
    let _ = alone.bind(&mappings.analyzers);
    alone
}

/// `query` on the `prefilter_field` of `field`, if it has one and OpenSearch asks it.
fn prefilter(
    ctx: &Context<'_>,
    field: &Derived,
    query: &Query,
) -> Result<Option<Compiled>, IndexError> {
    let Some(name) = field
        .prefilter_field
        .as_deref()
        .filter(|name| !name.is_empty())
    else {
        return Ok(None);
    };
    let mut query = query.clone();
    let place = match &mut query {
        Query::Term { field, .. } | Query::Terms { field, .. } => field,
        Query::Match(query) => &mut query.field,
        Query::MatchPhrase(query) => &mut query.field,
        Query::PhrasePrefix(query) => &mut query.field,
        Query::Places(query) => &mut query.field,
        Query::Spans(query) => &mut query.field,
        Query::TermPattern(query) => &mut query.field,
        Query::Fuzzy(query) => match &mut *query.fields {
            [(field, _)] => field,
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    name.clone_into(place);
    let why = match fields::lookup(ctx.mappings, name) {
        Some(FieldType::Text(_)) => {
            // The words of a keyword are not looked for one by one.
            if let (Query::Match(asked), "keyword") = (&query, field.kind.as_str()) {
                query = Query::Term {
                    field: name.to_owned(),
                    value: Value::String(compile::text(&asked.query)),
                    boost: 1.0,
                };
            }
            return compile::compile(&query, &ctx.unscored()).map(Some);
        }
        None => format!("prefilter_field[{name}] is not defined in the index mappings"),
        Some(other) => {
            let kind = ctx.mappings.type_name(name, other);
            format!("prefilter_field[{name}] should be of type text. Type found [{kind}].")
        }
    };
    Err(uncreated::by(
        ctx,
        IndexError::of(ErrorKind::MapperException, why),
    ))
}

/// What a match scores, before its boost.
#[derive(Debug)]
enum Scoring {
    /// 1, whatever the query is.
    Same,
    /// 1 for each word that the document has.
    Words,
    /// Nothing, and only documents that this finds are looked at.
    None(Arc<dyn TantivyQuery>),
}

/// A query on a derived field of a shard.
#[derive(Debug)]
struct Asked {
    field: OnShard,
    query: Query,
    mappings: Mappings,
    scoring: Scoring,
    boost: f32,
    shown: String,
}

/// The values of a document as JSON, and what a query makes of them.
type Known = HashMap<String, Option<Score>>;

impl Asked {
    /// The score of each of `sources`, documents with the values of the field, that matches.
    fn found(&self, sources: &[&str]) -> Result<Vec<Option<Score>>, IndexError> {
        let io = |err: TantivyError| IndexError::from(std::io::Error::other(err));
        let mut found = vec![None; sources.len()];
        let script = &self.field.script;
        let mut memory = script.memory()?;
        for source in sources {
            let values = fields::indexed(&self.mappings, "", source);
            memory.add((None, None), &values)?;
        }
        let searcher = memory.searcher()?;
        let ctx = script.among(&self.mappings, &searcher);
        let query = compile::compile(&self.query, &ctx)?;
        if sources.is_empty() {
            return Ok(found);
        }
        let weight = query
            .weight(EnableScoring::enabled_from_searcher(&searcher))
            .map_err(io)?;
        for reader in searcher.segment_readers() {
            let mut scorer = weight.scorer(reader, 1.0).map_err(io)?;
            while scorer.doc() != TERMINATED {
                let score = match self.scoring {
                    Scoring::Words => scorer.score(),
                    Scoring::Same => 1.0,
                    Scoring::None(_) => 0.0,
                };
                let place = usize::try_from(scorer.doc()).unwrap_or(usize::MAX);
                if let Some(found) = found.get_mut(place) {
                    *found = Some(score);
                }
                scorer.advance();
            }
        }
        Ok(found)
    }

    /// A document that has `values` in the field.
    fn source(&self, values: Vec<Value>) -> String {
        let mut value = Value::Array(values);
        for name in self.field.path.rsplit('.') {
            value = Value::Object(Map::from_iter([(name.to_owned(), value)]));
        }
        value.to_string()
    }
}

/// [`Asked`] as a query.
#[derive(Debug, Clone)]
struct OnField(Arc<Asked>);

impl TantivyQuery for OnField {
    fn weight(&self, scoring: EnableScoring<'_>) -> tantivy::Result<Box<dyn Weight>> {
        let filter = match &self.0.scoring {
            Scoring::None(filter) => {
                let schema = scoring.schema();
                let unscored = match scoring.searcher() {
                    Some(searcher) => EnableScoring::disabled_from_searcher(searcher),
                    None => EnableScoring::disabled_from_schema(schema),
                };
                Some(filter.weight(unscored)?)
            }
            _ => None,
        };
        Ok(Box::new(OnFieldWeight {
            asked: Arc::clone(&self.0),
            filter,
        }))
    }
}

struct OnFieldWeight {
    asked: Arc<Asked>,
    filter: Option<Box<dyn Weight>>,
}

impl OnFieldWeight {
    fn on(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Reading> {
        Reading::of(&self.asked, self.filter.as_deref(), reader, boost)
    }
}

impl Weight for OnFieldWeight {
    fn scorer(&self, reader: &SegmentReader, boost: Score) -> tantivy::Result<Box<dyn Scorer>> {
        Ok(Box::new(Postponed::new(self.on(reader, boost)?)))
    }

    fn explain(&self, reader: &SegmentReader, doc: DocId) -> tantivy::Result<Explanation> {
        let mut on = self.on(reader, 1.0)?;
        if !on.is_match(doc) {
            return Err(TantivyError::InvalidArgument(format!(
                "document {doc} does not match"
            )));
        }
        let shown = self.asked.shown.clone();
        Ok(Explanation::new_with_string(shown, on.score()))
    }
}
