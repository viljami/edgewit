//! The words of a span query to mark: those that its spans are made of, where they are. A query that takes the words of
//! another field for its own has each of its words marked in the field of the word, wherever it is, as in OpenSearch.

use super::{
    super::{
        compile::text,
        fuzzy::Rule as Near,
        normalized,
        span_query::{Like, Rule},
        spans::{Part, Span, found::Found, whole},
        term_pattern::{Kind, Matcher},
    },
    marker::Token,
    phrase::matching,
    terms::{Place, Word, starting_with},
};
use crate::mapping::Mappings;

/// A word with the field that it is looked for in.
pub type Placed = (String, Word);

/// `span` in `field` with the words that it is made of.
pub fn of_span(field: &str, span: &Span) -> Part<Word> {
    let all = |parts: &[Span]| parts.iter().map(|part| of_span(field, part)).collect();
    match span {
        Span::Word(word) => Part::Word(Word::Exact(word.clone())),
        Span::Start { start, .. } => Part::Any(
            starting_with(field, start)
                .map(Part::Word)
                .into_iter()
                .collect(),
        ),
        Span::Any(parts) => Part::Any(all(parts)),
        Span::Near(parts) => Part::phrase(all(parts)),
        Span::Gap(width) => Part::Gap(whole(*width)),
    }
}

/// `rule` with the words that it is made of.
pub fn of_rule(mappings: &Mappings, rule: &Rule) -> Part<Placed> {
    let all = |rules: &[Rule]| rules.iter().map(|rule| of_rule(mappings, rule)).collect();
    let one = |rule: &Rule| Box::new(of_rule(mappings, rule));
    let two =
        |rules: &[Rule; 2]| Box::new([of_rule(mappings, &rules[0]), of_rule(mappings, &rules[1])]);
    match rule {
        Rule::Term { field, value } => {
            let word = mappings.normalize(field, text(value));
            Part::Word((field.clone(), Word::Exact(word)))
        }
        Rule::Like(like) => of_like(mappings, like),
        Rule::Near {
            clauses,
            slop,
            in_order,
        } => Part::Near {
            parts: all(clauses),
            slop: *slop,
            in_order: *in_order,
        },
        Rule::Gap { width, .. } => Part::Gap(*width),
        Rule::Or(rules) => Part::Any(all(rules)),
        Rule::Not { rules, pre, post } => Part::Not(two(rules), *pre, *post),
        Rule::First { rule, end } => Part::First(one(rule), *end),
        Rule::Containing(rules) => Part::Containing(two(rules)),
        Rule::Within(rules) => Part::Within(two(rules)),
        Rule::Mask { rule, field } => Part::As(field.clone(), one(rule)),
    }
}

fn of_like(mappings: &Mappings, like: &Like) -> Part<Placed> {
    let field = like.field().to_owned();
    if let Some((path, start)) = like.kept_start(mappings) {
        // The word is the start itself, in a field that nobody asks for.
        let start = Part::Word((path, Word::Exact(start.to_owned())));
        return Part::As(field, Box::new(start));
    }
    let word = match like {
        Like::Pattern(query) => {
            let mut query = normalized::pattern(mappings, query).into_owned();
            query.case_insensitive &= query.kind != Kind::Prefix;
            Matcher::new(&query).ok().map(Word::Pattern)
        }
        Like::Range(range) => {
            let (low, high) = normalized::range(mappings, range).texts();
            Some(Word::Pattern(Matcher::between(low, high)))
        }
        Like::Fuzzy(query) => Some(Word::Fuzzy(
            query.value_on(mappings, &field),
            Near::of(query),
        )),
        Like::Refused(_) => None,
    };
    Part::Any(
        word.map(|word| Part::Word((field, word)))
            .into_iter()
            .collect(),
    )
}

/// Gives `take` every place in `tokens` that `span` is at.
pub fn places(span: &Part<Word>, tokens: &[Token<'_>], take: &mut impl FnMut(Place<'_>)) {
    let places = span.clone().found(&mut |word| {
        let found = matching(tokens, |token| word.is(token)).into_iter();
        let found = found.map(|at| {
            let start = u32::try_from(tokens[at].position).unwrap_or(u32::MAX);
            Found::word(start, vec![at])
        });
        found.collect()
    });
    let position = |at: i32| usize::try_from(at).unwrap_or(0);
    for found in places {
        take(Place {
            first: position(found.start),
            last: position(found.end - 1),
            tokens: &found.marks,
        });
    }
}
