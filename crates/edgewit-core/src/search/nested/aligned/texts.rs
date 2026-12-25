//! The text queries of a plan (ADR 0274).

use std::cell::RefCell;

use tantivy::{DocId, Score, SegmentReader};

use crate::{
    fields,
    mapping::FieldType,
    search::{
        bm25::{ByObject, TextQuery},
        boolean::conjunction_terms,
        compile::{Compiled, Context, compile},
        full_text::Match,
        nested::Nesting,
        places::{Place, Places},
        query::Query,
        rewrite::Method,
        text,
    },
};

/// The text field that `query` looks for words in.
pub fn field<'a>(ctx: &Context<'_>, query: &'a Query) -> Option<&'a str> {
    let field = match query {
        Query::Term { field, .. } => field,
        Query::Match(query) => &query.field,
        Query::MatchPhrase(query) => &query.field,
        Query::PhrasePrefix(query) => &query.field,
        Query::Places(query) => &query.field,
        Query::Fuzzy(query) => match query.fields.as_slice() {
            // Its words score.
            [(field, _)] if !query.options.rewrite.is_some_and(Method::is_constant) => field,
            _ => return None,
        },
        _ => return None,
    };
    let mapped = fields::lookup(ctx.mappings, field);
    matches!(mapped, Some(FieldType::Text(_))).then_some(field)
}

/// The text queries that a plan reads, each once.
#[derive(Default)]
pub struct Texts(Vec<Text>);

struct Text {
    /// The query it is made of, which tells it from others, and which of its parts it is.
    of: (*const Query, usize),
    query: TextQuery,
}

impl Texts {
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// The fields that have them.
    pub fn fields(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(|text| &*text.query.path)
    }

    /// The place of `query`, when it asks for words of a text.
    pub fn place(&mut self, ctx: &Context<'_>, query: &Query) -> Option<usize> {
        let of = (std::ptr::from_ref(query), 0);
        if let Some(known) = self.0.iter().position(|text| text.of == of) {
            return Some(known);
        }
        let compiled = compile(query, &on_objects(ctx)).ok()?;
        self.add(of, &compiled)
    }

    /// The place of a query for any of `words` of the field at `path`, which `query` stands for.
    pub fn place_any(
        &mut self,
        ctx: &Context<'_>,
        query: &Query,
        path: &str,
        words: Vec<String>,
    ) -> Option<usize> {
        let of = (std::ptr::from_ref(query), 0);
        let place = Place { words, position: 0 };
        let any = Query::Places(Places {
            field: path.to_owned(),
            places: vec![place],
            slop: 0,
            max_expansions: None,
            boost: 1.0,
        });
        let compiled = compile(&any, &on_objects(ctx)).ok()?;
        self.add(of, &compiled)
    }

    /// The places of the words of `query`, each a clause of the `bool` around it, when Lucene takes them so.
    pub fn parts(&mut self, ctx: &Context<'_>, query: &Match, whole: &Query) -> Option<Vec<usize>> {
        let parts = text::disjunction_parts(&on_objects(ctx), query).ok()??;
        let parts = parts.iter().zip(1..);
        let whole = std::ptr::from_ref(whole);
        parts
            .map(|(part, at)| self.add((whole, at), part))
            .collect()
    }

    /// The places of the words of `query`, a clause that must match, when all of them must.
    pub fn all_parts(&mut self, ctx: &Context<'_>, query: &Query) -> Option<Vec<usize>> {
        let compiled = compile(query, &on_objects(ctx)).ok()?;
        let parts = conjunction_terms(&compiled)?;
        let whole = std::ptr::from_ref(query);
        let parts = parts.iter().zip(1..);
        parts
            .map(|(part, at)| self.add((whole, at), part))
            .collect()
    }

    fn add(&mut self, of: (*const Query, usize), compiled: &Compiled) -> Option<usize> {
        let query = compiled.downcast_ref::<TextQuery>()?.clone();
        self.0.push(Text { of, query });
        Some(self.0.len() - 1)
    }

    /// Multiplies the scores of the query at `place`.
    pub fn boost(&mut self, place: usize, boost: Score) {
        let query = &mut self.0[place].query;
        query.boost *= boost;
    }

    /// The queries on a segment.
    ///
    /// # Errors
    ///
    /// Any failure to read the postings.
    pub fn open(&self, reader: &SegmentReader) -> tantivy::Result<Vec<Opened>> {
        let texts = self.0.iter();
        texts.map(|text| Opened::new(&text.query, reader)).collect()
    }
}

/// `ctx` for what an object may match.
pub fn on_objects<'a>(ctx: &Context<'a>) -> Context<'a> {
    Context {
        nesting: Nesting {
            candidates: true,
            ..ctx.nesting
        },
        ..*ctx
    }
}

/// What each object of a document scores, `None` for one that does not match; or `None` when nothing tells.
type Scores = Option<Vec<Option<Score>>>;

/// A text query on a segment, and what it said of the last document.
pub struct Opened {
    by_object: RefCell<ByObject>,
    last: RefCell<(Option<DocId>, Scores)>,
}

impl Opened {
    fn new(query: &TextQuery, reader: &SegmentReader) -> tantivy::Result<Self> {
        Ok(Self {
            by_object: RefCell::new(ByObject::open(query, reader)?),
            last: RefCell::default(),
        })
    }

    /// Goes to `doc`, after those before it: how many objects it has, 0 when none has a text; `None` when it does not tell.
    pub fn go(&self, doc: DocId) -> Option<usize> {
        let mut last = self.last.borrow_mut();
        if last.0 != Some(doc) {
            *last = (Some(doc), self.by_object.borrow_mut().scores(doc));
        }
        last.1.as_ref().map(Vec::len)
    }

    /// Which objects of the document match, a bit for each.
    pub fn met(&self) -> u64 {
        let last = self.last.borrow();
        let scores = last.1.iter().flatten().zip(0..u64::BITS);
        scores.fold(0, |met, (score, object)| {
            met | u64::from(score.is_some()) << object
        })
    }

    /// The score of an object of the document.
    pub fn score(&self, object: usize) -> Score {
        let last = self.last.borrow();
        let score = last.1.as_ref().and_then(|scores| *scores.get(object)?);
        score.unwrap_or_default()
    }
}
