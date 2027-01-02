//! Why a document does not match a query, as Lucene says it.

use serde_json::{Value, json};
use tantivy::{
    DocAddress, DocId, DocSet, SegmentReader,
    query::{EnableScoring, Weight},
};

use super::{at, boosted, executed, io, original, told, unboosted};
use crate::{
    error::IndexError,
    fields,
    mapping::{FieldType, Mappings},
    search::{
        bm25::TextQuery,
        boolean::inline::lone_clause,
        column::Columns,
        combined_fields,
        compile::{self, Compiled, Context},
        describe::{self, describe},
        full_text::{Match, MatchPhrase, Operator},
        match_none::REASON,
        minimum::minimum_should_match,
        phrase_prefix::PhrasePrefix,
        query::{Bool, Query},
        related::Related,
    },
    stop,
};

/// What Lucene says of a document that has the words of a phrase, but not side by side.
const NO_PHRASE: &str = "no matching phrase";

/// The explanation of the document at `address`, which `query`, compiled as `compiled`, does not match.
///
/// # Errors
///
/// Those of the query.
pub(super) fn why(
    ctx: &Context<'_>,
    query: &Query,
    compiled: &Compiled,
    address: DocAddress,
) -> Result<Value, IndexError> {
    let (mappings, doc) = (ctx.mappings, address.doc_id);
    let reader = ctx.searcher.segment_reader(address.segment_ord);
    let description = match query {
        Query::MatchNone => REASON.to_owned(),
        Query::Nested(_) => "Not a match".to_owned(),
        Query::Bool(bool) if !is_nothing(compiled) => {
            return match lone_clause(query, true) {
                Query::Bool(_) => match constant(ctx, bool) {
                    Some(name) => Ok(leaf(&format!("{name} doesn't match id {doc}"))),
                    None => of_bool(ctx, bool, address),
                },
                lone => Ok(at(ctx, lone, address)?.1),
            };
        }
        Query::Match(_) if let Some(text) = several_words(compiled) => {
            return of_words(text, reader, doc);
        }
        Query::Related(related) => unrelated(related, ctx, reader, doc)?,
        Query::Intervals(_) => "no matching intervals".to_owned(),
        Query::Span(_) => "no matching term".to_owned(),
        Query::CombinedFields(query) if combined_fields::is_one_word(mappings, query) => {
            "no matching term".to_owned()
        }
        Query::MatchPhrase(MatchPhrase {
            field,
            query,
            analyzer,
            ..
        }) if has_words(
            ctx,
            (reader, doc),
            &words(field, query, analyzer.as_ref(), false),
        )? =>
        {
            NO_PHRASE.to_owned()
        }
        Query::PhrasePrefix(PhrasePrefix {
            field,
            query,
            analyzer,
            ..
        }) if has_words(
            ctx,
            (reader, doc),
            &words(field, &query.as_str().into(), analyzer.as_ref(), true),
        )? =>
        {
            NO_PHRASE.to_owned()
        }
        Query::ConstantScore { filter, .. } => {
            let filter = told::filtering(filter, ctx);
            format!("ConstantScore({filter}) doesn't match id {doc}")
        }
        _ => unmatched(query, mappings, doc),
    };
    Ok(leaf(&description))
}

/// The words of `query`, when a document is scored by several.
fn several_words(query: &Compiled) -> Option<&TextQuery> {
    let text = query.downcast_ref::<TextQuery>()?;
    (text.clauses.len() > 1).then_some(text)
}

/// Each word of `text` as a query of its own.
fn each_word(text: &TextQuery) -> impl Iterator<Item = TextQuery> {
    text.clauses.iter().map(|clause| TextQuery {
        clauses: vec![clause.clone()],
        minimum: 1,
        ..text.clone()
    })
}

/// What the words of a text say of a document that has too few of them.
fn of_words(text: &TextQuery, reader: &SegmentReader, doc: DocId) -> Result<Value, IndexError> {
    let mut clauses = Clauses::default();
    let all = text.minimum == text.clauses.len();
    for word in each_word(text) {
        clauses.word(&word, all, reader, doc)?;
    }
    Ok(clauses.shown(text.minimum))
}

fn leaf(description: &str) -> Value {
    json!({"value": 0.0, "description": description, "details": []})
}

/// Whether Lucene finds out that `query` matches no document before it looks at one.
fn is_nothing(query: &Compiled) -> bool {
    query.downcast_ref::<tantivy::query::EmptyQuery>().is_some()
}

/// What Lucene makes of `query` when it only filters.
fn constant(ctx: &Context<'_>, query: &Bool) -> Option<String> {
    let [must, should, not] = [&query.must, &query.should, &query.must_not];
    let is_every = |query: &Query| matches!(query, Query::MatchAll { .. });
    let scores = !must.iter().all(is_every) || !should.is_empty() || !not.is_empty();
    if scores || query.filter.is_empty() || (must.is_empty() && query.filter.len() > 1) {
        return None;
    }
    let filters = query.filter.iter();
    let filters: Vec<String> = filters.map(|filter| told::filtering(filter, ctx)).collect();
    let filters = told::joined(&filters, &[], &[], 0);
    Some(format!("ConstantScore({filters})"))
}

/// What each clause of a `bool` says of a document that it does not match.
#[derive(Default)]
struct Clauses {
    details: Vec<Value>,
    /// Whether a clause that must or must not match does not hold.
    fails: bool,
    matched: usize,
    should: usize,
}

/// Lucene's `BooleanWeight.explain` for a document that does not match.
fn of_bool(ctx: &Context<'_>, query: &Bool, address: DocAddress) -> Result<Value, IndexError> {
    let mut clauses = Clauses::default();
    for clause in &query.must {
        clauses.must(ctx, clause, address)?;
    }
    for clause in &query.must_not {
        clauses.must_not(ctx, clause, address)?;
    }
    let minimum = query.minimum_should_match.as_deref();
    let minimum = minimum.map_or(0, |spec| minimum_should_match(spec, query.should.len()));
    let is_optional = minimum == 0 && !(query.must.is_empty() && query.filter.is_empty());
    for clause in &query.should {
        clauses.should(ctx, clause, address, is_optional)?;
    }
    // What is scored is required already.
    for clause in query
        .filter
        .iter()
        .filter(|clause| !query.must.contains(clause))
    {
        clauses.filter(ctx, clause, address)?;
    }
    let only_not = query.must.is_empty() && query.should.is_empty() && query.filter.is_empty();
    if only_not {
        clauses.details.push(required(told::EVERY));
    }
    if query.boost.to_bits() != 1.0_f32.to_bits() {
        for scoring in &mut clauses.details {
            if scoring["value"] != json!(0.0) {
                *scoring = boosted::hand_down(scoring.take(), query.boost);
            }
        }
    }
    Ok(clauses.shown(minimum))
}

/// What a `filter` clause called `name` says of a document that it matches.
fn required(name: &str) -> Value {
    super::tree(&told::required(name.to_owned()))
}

/// What a clause says with `why` it does not hold.
fn refused(what: &str, name: &str, why: &Value) -> Value {
    json!({"value": 0.0, "description": format!("{what} ({name})"), "details": [why]})
}

impl Clauses {
    fn shown(self, minimum: usize) -> Value {
        let description = if self.fails {
            "Failure to meet condition(s) of required/prohibited clause(s)".to_owned()
        } else if self.matched == 0 {
            "No matching clauses".to_owned()
        } else {
            format!(
                "Failure to match minimum number of optional clauses: {minimum}, matched: {}",
                self.should
            )
        };
        json!({"value": 0.0, "description": description, "details": self.details})
    }

    /// A word that the document must have, or may.
    fn word(
        &mut self,
        word: &TextQuery,
        is_required: bool,
        reader: &SegmentReader,
        doc: DocId,
    ) -> Result<(), IndexError> {
        let explained = word.explain(reader, doc);
        stop::check()?;
        let matches = explained.is_ok();
        self.fails |= is_required && !matches;
        self.matched += usize::from(matches);
        self.should += usize::from(matches && !is_required);
        self.details.push(if let Ok(explanation) = explained {
            super::tree(&explanation)
        } else {
            let kind = if is_required { "required" } else { "optional" };
            let why = leaf("no matching term");
            refused(&format!("no match on {kind} clause"), &word.shown(), &why)
        });
        Ok(())
    }

    fn must(
        &mut self,
        ctx: &Context<'_>,
        clause: &Query,
        address: DocAddress,
    ) -> Result<(), IndexError> {
        let clause = lone_clause(clause, true);
        // Lucene has the clauses of a `bool` that only requires some in those of the one around it.
        if let Query::Bool(inner) = clause
            && is_conjunction(inner)
        {
            for clause in &inner.must {
                self.must(ctx, clause, address)?;
            }
            for clause in &inner.must_not {
                self.must_not(ctx, clause, address)?;
            }
            for clause in &inner.filter {
                self.filter(ctx, clause, address)?;
            }
            return Ok(());
        }
        if let Query::Match(_) = clause {
            let compiled = compile::compile(clause, ctx)?;
            if let Some(text) = several_words(&compiled)
                && text.minimum == text.clauses.len()
            {
                let reader = ctx.searcher.segment_reader(address.segment_ord);
                for word in each_word(text) {
                    self.word(&word, true, reader, address.doc_id)?;
                }
                return Ok(());
            }
        }
        let (matches, explanation) = scoring(ctx, clause, address)?;
        self.fails |= !matches;
        self.matched += usize::from(matches);
        self.details.push(if matches {
            explanation
        } else {
            let name = original(describe(clause, ctx.mappings));
            refused("no match on required clause", &name, &explanation)
        });
        Ok(())
    }

    fn should(
        &mut self,
        ctx: &Context<'_>,
        clause: &Query,
        address: DocAddress,
        is_optional: bool,
    ) -> Result<(), IndexError> {
        let clause = lone_clause(clause, true);
        let (matches, explanation) = scoring(ctx, clause, address)?;
        if is_optional && !matches {
            return Ok(());
        }
        self.matched += usize::from(matches);
        self.should += usize::from(matches);
        self.details.push(if matches {
            explanation
        } else {
            let name = original(describe(clause, ctx.mappings));
            refused("no match on optional clause", &name, &explanation)
        });
        Ok(())
    }

    fn filter(
        &mut self,
        ctx: &Context<'_>,
        clause: &Query,
        address: DocAddress,
    ) -> Result<(), IndexError> {
        let clause = lone_clause(clause, false);
        let (matches, explanation) = at(ctx, clause, address)?;
        let name = told::filtering(clause, ctx);
        self.fails |= !matches;
        self.matched += usize::from(matches);
        self.details.push(if matches {
            required(&name)
        } else {
            let why = match clause {
                Query::Term { .. } | Query::Match(_) | Query::MatchPhrase(_)
                    if explanation["details"] == json!([]) && !is_named(&explanation) =>
                {
                    explanation
                }
                _ => leaf(&format!("{name} doesn't match id {}", address.doc_id)),
            };
            refused("no match on required clause", &name, &why)
        });
        Ok(())
    }

    fn must_not(
        &mut self,
        ctx: &Context<'_>,
        clause: &Query,
        address: DocAddress,
    ) -> Result<(), IndexError> {
        let clause = lone_clause(clause, false);
        if at(ctx, clause, address)?.0 {
            let name = told::filtering(clause, ctx);
            let why = json!({"value": 1.0, "description": name, "details": []});
            self.fails = true;
            let refused = refused("match on prohibited clause", &name, &why);
            self.details.push(refused);
        }
        Ok(())
    }
}

/// What a clause that scores says. A range that stands alone need not find every document, and is called otherwise.
fn scoring(
    ctx: &Context<'_>,
    clause: &Query,
    address: DocAddress,
) -> Result<(bool, Value), IndexError> {
    let (matches, mut explanation) = at(ctx, clause, address)?;
    if let Query::Range(_) = clause
        && let Some(name) = told::name(clause, ctx)
    {
        explanation["description"] = if matches {
            name.into()
        } else {
            format!("{name} doesn't match id {}", address.doc_id).into()
        };
    }
    Ok((matches, explanation))
}

/// Whether `explanation` only names the query.
fn is_named(explanation: &Value) -> bool {
    let description = explanation["description"].as_str();
    description.is_some_and(|shown| shown.contains(" doesn't match id "))
}

/// Whether `query` only requires and refuses clauses.
fn is_conjunction(query: &Bool) -> bool {
    query.should.is_empty()
        && query.minimum_should_match.is_none()
        && query.boost.to_bits() == 1.0_f32.to_bits()
        && !(query.must.is_empty() && query.filter.len() == 1)
        && !(query.must.is_empty() && query.filter.is_empty())
}

/// Why Lucene says that `doc` is none of those that `related` finds.
fn unrelated(
    related: &Related,
    ctx: &compile::Context<'_>,
    reader: &SegmentReader,
    doc: DocId,
) -> Result<String, IndexError> {
    let join = ctx.mappings.join();
    let ids = join.and_then(|join| Some(join.ids(related.parent(&join)?)));
    let id = match ids {
        Some(ids) => Columns::open(reader, &ids).map_err(io)?.texts(doc).pop(),
        None => None,
    };
    Ok(id.map_or_else(
        || "Not a match".to_owned(),
        |id| format!("Not a match, join value {id}"),
    ))
}

/// The words of a phrase, wherever they stand.
fn words(field: &str, text: &Value, analyzer: Option<&String>, last_is_prefix: bool) -> Match {
    Match {
        operator: Operator::And,
        analyzer: analyzer.cloned(),
        last_is_prefix,
        ..Match::new(field, text.clone())
    }
}

/// Whether the document has all `words` in a field that is scored.
fn has_words(
    ctx: &compile::Context<'_>,
    (reader, doc): (&SegmentReader, DocId),
    words: &Match,
) -> Result<bool, IndexError> {
    if !is_scored(ctx.mappings, &words.field) {
        return Ok(false);
    }
    let compiled = compile::compile(&Query::Match(words.clone()), ctx)?;
    let weight = compiled.weight(EnableScoring::disabled_from_searcher(ctx.searcher));
    let mut scorer = weight
        .and_then(|weight| weight.scorer(reader, 1.0))
        .map_err(io)?;
    Ok(scorer.doc() <= doc && scorer.seek(doc) == doc)
}

/// Whether the field at `path` is a `text` whose words are scored.
fn is_scored(mappings: &Mappings, path: &str) -> bool {
    matches!(fields::lookup(mappings, path), Some(FieldType::Text(text)) if !text.match_only)
}

/// Why Lucene says that `doc` does not match `query`: the reason that nothing would, if there is one.
fn unmatched(query: &Query, mappings: &Mappings, doc: DocId) -> String {
    let shown = describe(query, mappings);
    let shown = executed(unboosted(&shown).map_or(&*shown, |(query, _)| query));
    let reason = shown.strip_prefix("MatchNoDocsQuery(\"");
    if let Some(reason) = reason.and_then(|reason| reason.strip_suffix("\")")) {
        return reason.to_owned();
    }
    let is_one_word = !shown.contains([' ', '*', '~', '"']);
    match query {
        Query::FunctionScore(query) => unmatched(&query.query, mappings, doc),
        Query::Boosting(query) => unmatched(&query.positive, mappings, doc),
        Query::Blended(_) => "No matching clause".to_owned(),
        Query::DisMax { queries, .. } => match queries.as_slice() {
            [only] => unmatched(only, mappings, doc),
            _ => "No matching clause".to_owned(),
        },
        Query::MultiMatch(query) => describe::only(mappings, query).map_or_else(
            || "No matching clause".to_owned(),
            |only| unmatched(&only, mappings, doc),
        ),
        Query::MatchPhrase(MatchPhrase { field, .. })
        | Query::PhrasePrefix(PhrasePrefix { field, .. })
            if is_scored(mappings, field) && shown.contains(":\"") =>
        {
            "no matching terms".to_owned()
        }
        Query::Term { field, .. }
        | Query::Match(Match { field, .. })
        | Query::MatchPhrase(MatchPhrase { field, .. })
            if is_scored(mappings, field) && is_one_word =>
        {
            "no matching term".to_owned()
        }
        _ => format!("{shown} doesn't match id {doc}"),
    }
}
