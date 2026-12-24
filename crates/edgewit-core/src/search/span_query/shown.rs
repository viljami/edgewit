//! A span query as Lucene shows it.

use super::{Like, Rule};
use crate::{
    fields,
    mapping::Mappings,
    search::{
        compile::text,
        describe::{describe, places},
        query::Query,
    },
};

#[must_use]
pub fn rule(mappings: &Mappings, asked: &Rule) -> String {
    let all = |rules: &[Rule]| -> Vec<String> {
        rules.iter().map(|asked| rule(mappings, asked)).collect()
    };
    let two = |rules: &[Rule; 2]| [rule(mappings, &rules[0]), rule(mappings, &rules[1])];
    match asked {
        Rule::Term { field, value } => {
            let word = mappings.normalize(field, text(value));
            format!("{field}:{word}")
        }
        Rule::Like(asked) => like(mappings, asked),
        Rule::Near { clauses, .. } if clauses.len() == 1 => match &clauses[0] {
            Rule::Gap { .. } => "MatchNoDocsQuery(\"No query left after rewrite.\")".to_owned(),
            only => rule(mappings, only),
        },
        Rule::Near {
            clauses,
            slop,
            in_order,
        } => places::near(&all(clauses), *slop, *in_order),
        Rule::Gap { width, .. } => places::gap(*width),
        Rule::Or(rules) => places::any_span(&all(rules)),
        Rule::Not { rules, pre, post } => places::without(&two(rules), *pre, *post),
        Rule::First { rule: asked, end } => places::first(&rule(mappings, asked), *end),
        Rule::Containing(rules) => places::two("SpanContaining", &two(rules)),
        Rule::Within(rules) => places::two("SpanWithin", &two(rules)),
        Rule::Mask { rule: asked, field } => places::masked(&rule(mappings, asked), field),
    }
}

fn like(mappings: &Mappings, asked: &Like) -> String {
    if fields::lookup(mappings, asked.field()).is_none() {
        return "SpanMatchNoDocsQuery(\"Inner query rewrote to match_none\")".to_owned();
    }
    if let Some((path, start)) = asked.kept_start(mappings) {
        return places::masked(&format!("{path}:{start}"), asked.field());
    }
    format!("SpanMultiTermQueryWrapper({})", words(mappings, asked))
}

/// The query that stands for the words, without its boost.
#[must_use]
pub fn words(mappings: &Mappings, asked: &Like) -> String {
    let query = match asked.query() {
        Query::TermPattern(mut query) => {
            query.boost = 1.0;
            Query::TermPattern(query)
        }
        Query::Fuzzy(mut query) => {
            query.boost = 1.0;
            Query::Fuzzy(query)
        }
        Query::Range(mut query) => {
            query.boost = 1.0;
            Query::Range(query)
        }
        query => query,
    };
    describe(&query, mappings)
}
