//! Each of Lucene's rewrites, alone and in turn.

use tantivy::{Term, query::EmptyQuery, schema::Field};

use super::{
    super::super::{
        bm25::{Clause, Stats, TextQuery},
        compile::Compiled,
    },
    super::built,
    Clauses, Item, without_boosts,
};
use crate::similarity::Held;

mod nested;

const PATH: &str = "body";

fn clause(word: &str, boost: f32) -> Clause {
    Clause {
        others: Vec::new(),
        terms: vec![(Term::from_field_text(Field::from_field_id(0), word), 0)],
        boost,
        idf: 1.0,
        held: vec![Held::once(1)],
        slop: 0,
    }
}

/// A text query of `words`, `minimum` of which must match.
fn text(words: &[(&str, f32)], minimum: usize) -> Compiled {
    Box::new(TextQuery {
        field: Field::from_field_id(0),
        path: PATH.to_owned(),
        clauses: words
            .iter()
            .map(|&(word, boost)| clause(word, boost))
            .collect(),
        minimum,
        boost: 1.0,
        stats: Stats::default(),
    })
}

/// A text query of `words` with a boost around it, as a boosted `match` has.
fn boosted_text(words: &[&str], minimum: usize, boost: f32) -> Compiled {
    let words: Vec<(&str, f32)> = words.iter().map(|&word| (word, 1.0)).collect();
    let mut query = text(&words, minimum);
    query
        .downcast_mut::<TextQuery>()
        .expect("a text query")
        .boost = boost;
    query
}

fn word(word: &str) -> Compiled {
    text(&[(word, 1.0)], 1)
}

fn boosted(word: &str, boost: f32) -> Compiled {
    text(&[(word, boost)], 1)
}

/// A pure disjunction of single words, as `boolean` builds it.
fn disjunction(words: &[&str]) -> Item {
    Item {
        whole: Some(text(
            &words.iter().map(|&word| (word, 1.0)).collect::<Vec<_>>(),
            1,
        )),
        parts: Some(words.iter().map(|&one| word(one)).collect()),
    }
}

fn items(queries: Vec<Compiled>) -> Vec<Item> {
    queries.into_iter().map(Item::single).collect()
}

/// A query as `word^boost`, its clauses joined by `+` when all must match and `|` when any may.
fn show(query: &Compiled) -> String {
    let text = query.downcast_ref::<TextQuery>().expect("a text query");
    let words: Vec<String> = text
        .clauses
        .iter()
        .map(|clause| {
            let value = clause.terms[0].0.value();
            format!("{}^{}", value.as_str().unwrap_or_default(), clause.boost)
        })
        .collect();
    let words = words.join(if text.minimum > 1 { "+" } else { "|" });
    if text.boost.to_bits() == 1.0_f32.to_bits() {
        words
    } else {
        format!("({words})^{}", text.boost)
    }
}

fn shown(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| item.whole.as_ref().map(show))
        .collect()
}

fn showns(queries: &[Compiled]) -> Vec<String> {
    queries.iter().map(show).collect()
}

/// The clauses of a `bool`, those of `filter` without boosts, as `boolean` hands them over.
fn clauses(must: Vec<Item>, filter: Vec<Compiled>, should: Vec<Item>, minimum: usize) -> Clauses {
    Clauses {
        must,
        filter: filter.into_iter().map(without_boosts).collect(),
        must_not: Vec::new(),
        should,
        minimum,
    }
}

fn rewritten(mut clauses: Clauses) -> Clauses {
    clauses.rewrite();
    clauses
}

#[test]
fn a_filter_that_is_also_a_must_is_dropped() {
    let done = rewritten(clauses(
        items(vec![word("a")]),
        vec![boosted("a", 3.0), word("b")],
        Vec::new(),
        0,
    ));
    assert_eq!(shown(&done.must), ["a^1"]);
    assert_eq!(showns(&done.filter), ["b^1"]);
}

#[test]
fn a_should_that_is_also_a_filter_becomes_a_must() {
    let done = rewritten(clauses(
        Vec::new(),
        vec![word("a"), word("z")],
        items(vec![word("a"), word("b"), word("c")]),
        2,
    ));
    // Required now, `a` is dropped from `filter`; one fewer `should` needs to match.
    assert_eq!(shown(&done.must), ["a^1"]);
    assert_eq!(showns(&done.filter), ["z^1"]);
    assert_eq!(shown(&done.should), ["b^1", "c^1"]);
    assert_eq!(done.minimum, 1);
}

#[test]
fn repeated_shoulds_merge_with_their_boosts_summed() {
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        items(vec![
            word("a"),
            word("b"),
            boosted("a", 2.0),
            boosted("a", 0.5),
        ]),
        1,
    ));
    assert_eq!(shown(&done.should), ["a^3.5", "b^1"]);
}

#[test]
fn repeated_shoulds_stay_apart_when_two_must_match() {
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        items(vec![word("a"), word("b"), word("a")]),
        2,
    ));
    assert_eq!(shown(&done.should), ["a^1", "b^1", "a^1"]);
    assert_eq!(done.minimum, 2);
}

#[test]
fn repeated_musts_merge_with_their_boosts_summed() {
    let done = rewritten(clauses(
        items(vec![word("a"), word("b"), boosted("a", 2.0)]),
        Vec::new(),
        items(vec![word("c")]),
        0,
    ));
    assert_eq!(shown(&done.must), ["a^3", "b^1"]);
    assert_eq!(shown(&done.should), ["c^1"]);
}

#[test]
fn nested_disjunctions_in_should_are_inlined() {
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        vec![disjunction(&["a", "b"]), Item::single(word("c"))],
        0,
    ));
    assert_eq!(shown(&done.should), ["a^1", "b^1", "c^1"]);
}

#[test]
fn nested_disjunctions_stay_whole_when_two_must_match() {
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        vec![
            disjunction(&["a", "b"]),
            Item::single(word("c")),
            Item::single(word("d")),
        ],
        2,
    ));
    assert_eq!(shown(&done.should), ["a^1|b^1", "c^1", "d^1"]);
}

#[test]
fn conjunctions_in_must_are_inlined_unless_boosted() {
    let done = rewritten(clauses(
        items(vec![
            text(&[("a", 1.0), ("b", 1.0)], 2),
            boosted_text(&["c", "d"], 2, 2.0),
        ]),
        Vec::new(),
        items(vec![word("e")]),
        0,
    ));
    assert_eq!(shown(&done.must), ["a^1", "b^1", "(c^1+d^1)^2"]);
}

#[test]
fn conjunctions_in_filter_are_inlined_even_boosted() {
    let done = rewritten(clauses(
        items(vec![word("z")]),
        vec![boosted_text(&["c", "d"], 2, 2.0)],
        Vec::new(),
        0,
    ));
    assert_eq!(showns(&done.filter), ["c^1", "d^1"]);
}

#[test]
fn shoulds_that_all_must_match_become_musts() {
    let done = rewritten(clauses(
        items(vec![word("a")]),
        Vec::new(),
        items(vec![word("b"), word("c")]),
        2,
    ));
    assert_eq!(shown(&done.must), ["a^1", "b^1", "c^1"]);
    assert!(done.should.is_empty());
    assert_eq!(done.minimum, 0);
}

#[test]
fn a_lone_must_disjunction_becomes_the_shoulds() {
    let done = rewritten(clauses(
        vec![disjunction(&["a", "b"])],
        Vec::new(),
        Vec::new(),
        0,
    ));
    assert!(done.must.is_empty());
    assert_eq!(shown(&done.should), ["a^1", "b^1"]);
    assert_eq!(done.minimum, 1);
}

#[test]
fn a_must_disjunction_beside_shoulds_stays() {
    let done = rewritten(clauses(
        vec![disjunction(&["a", "b"])],
        Vec::new(),
        items(vec![word("c")]),
        0,
    ));
    assert_eq!(shown(&done.must), ["a^1|b^1"]);
    assert_eq!(shown(&done.should), ["c^1"]);
}

#[test]
fn rewrites_repeat_until_none_applies() {
    // The disjunction inlines into `a`, `b`, `a`; the two `a`s then merge.
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        vec![disjunction(&["a", "b"]), Item::single(word("a"))],
        0,
    ));
    assert_eq!(shown(&done.should), ["a^2", "b^1"]);
}

#[test]
fn a_should_disjunction_that_is_also_a_filter_becomes_a_must() {
    let done = rewritten(clauses(
        Vec::new(),
        vec![text(&[("b", 1.0), ("a", 1.0)], 1)],
        vec![disjunction(&["a", "b"]), Item::single(word("c"))],
        0,
    ));
    assert_eq!(shown(&done.must), ["a^1|b^1"]);
    assert_eq!(shown(&done.should), ["c^1"]);
}

#[test]
fn a_conjunction_is_no_filter_of_its_words() {
    let done = rewritten(clauses(
        Vec::new(),
        vec![text(&[("a", 1.0), ("b", 1.0), ("q", 1.0)], 2)],
        items(vec![text(&[("a", 1.0), ("b", 1.0), ("q", 1.0)], 1)]),
        0,
    ));
    assert_eq!(shown(&done.should), ["a^1|b^1|q^1"]);
    assert!(done.must.is_empty());
}

/// A query that no document can match.
fn nothing() -> Compiled {
    Box::new(EmptyQuery)
}

#[test]
fn a_should_that_nothing_can_match_is_dropped() {
    let none = Item {
        whole: None,
        parts: Some(vec![nothing(), nothing()]),
    };
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        vec![Item::single(nothing()), none, Item::single(word("a"))],
        1,
    ));
    assert_eq!(done.should.len(), 0);
    assert_eq!(shown(&done.must), ["a^1"]);
    assert!(!done.is_impossible());
}

#[test]
fn a_bool_with_a_required_clause_that_nothing_can_match_is_impossible() {
    let a = || items(vec![word("a")]);
    let must = vec![Item::single(word("a")), Item::single(nothing())];
    assert!(rewritten(clauses(must, Vec::new(), Vec::new(), 0)).is_impossible());
    assert!(rewritten(clauses(a(), vec![nothing()], Vec::new(), 0)).is_impossible());
    assert!(rewritten(clauses(a(), Vec::new(), a(), 2)).is_impossible());
    let only_should = vec![Item::single(nothing())];
    assert!(rewritten(clauses(Vec::new(), Vec::new(), only_should, 0)).is_impossible());
    assert!(!rewritten(clauses(a(), vec![word("b")], Vec::new(), 0)).is_impossible());
}

#[test]
fn repeated_matches_of_several_words_merge_in_any_order_of_their_words() {
    let done = rewritten(clauses(
        items(vec![
            text(&[("a", 1.0), ("b", 1.0), ("c", 1.0)], 2),
            boosted_text(&["c", "b", "a"], 2, 2.0),
            text(&[("a", 1.0), ("b", 1.0), ("d", 1.0)], 2),
        ]),
        Vec::new(),
        Vec::new(),
        0,
    ));
    assert_eq!(shown(&done.must), ["(a^1+b^1+c^1)^3", "a^1+b^1+d^1"]);
}

#[test]
fn a_disjunction_merged_with_its_repeat_is_not_inlined() {
    let done = rewritten(clauses(
        Vec::new(),
        Vec::new(),
        vec![disjunction(&["a", "b"]), disjunction(&["b", "a"])],
        0,
    ));
    assert_eq!(shown(&done.should), ["(a^1|b^1)^2"]);
}

#[test]
fn a_disjunction_of_one_word_twice_is_that_word() {
    let item = Item::new(None, Some(vec![word("a"), boosted("a", 2.0)]));
    assert!(item.parts.is_none());
    assert_eq!(show(&item.into_whole()), "a^3");
}

#[test]
fn a_filter_of_words_that_all_must_match_equals_no_clause_that_scores() {
    let both = || text(&[("a", 1.0), ("b", 1.0)], 2);
    let done = rewritten(clauses(
        Vec::new(),
        vec![both()],
        vec![Item::single(both()), Item::single(word("c"))],
        0,
    ));
    assert!(done.must.is_empty());
    assert_eq!(shown(&done.should), ["a^1+b^1", "c^1"]);
    assert_eq!(showns(&done.filter), ["a^1", "b^1"]);
}

#[test]
fn clauses_whose_score_nobody_reads_only_filter_and_lose_their_boosts() {
    let of = |must, minimum| {
        let should = vec![Item::single(boosted("b", 2.0)), disjunction(&["c", "d"])];
        let mut clauses = clauses(must, Vec::new(), should, minimum);
        clauses.unscored();
        clauses
    };
    let required = of(items(vec![boosted_text(&["a", "z"], 1, 3.0)]), 0);
    assert!(required.must.is_empty());
    assert_eq!(showns(&required.filter), ["a^1|z^1"]);
    assert!(required.should.is_empty());

    let asked = of(items(vec![word("a")]), 1);
    assert_eq!(shown(&asked.should), ["b^1", "c^1|d^1"]);
    let alone = of(Vec::new(), 0);
    assert_eq!(shown(&alone.should), ["b^1", "c^1|d^1"]);
}

#[test]
fn a_boost_around_one_word_is_its_own() {
    let around = |query| super::boosted(query, 2.0).map(|query| show(&query));
    assert_eq!(around(boosted("a", 1.5)).ok().unwrap(), "a^3");
    let two = boosted_text(&["a", "b"], 1, 1.5);
    assert_eq!(around(two).ok().unwrap(), "(a^1|b^1)^3");
    assert!(around(nothing()).is_err());
}

#[test]
fn a_bool_of_one_clause_is_that_clause_with_the_boost_around_it() {
    let of = |must, filter, should, minimum, boost| {
        built(
            clauses(must, filter, should, minimum),
            boost,
            (false, false),
        )
    };
    let one = |query| items(vec![query]);
    let none = Vec::new;
    assert_eq!(show(&of(one(word("a")), none(), Vec::new(), 0, 1.0)), "a^1");
    assert_eq!(show(&of(one(word("a")), none(), Vec::new(), 0, 2.0)), "a^2");
    let both = one(text(&[("a", 1.0), ("b", 1.0), ("c", 1.0)], 2));
    assert_eq!(
        show(&of(Vec::new(), none(), both, 0, 2.0)),
        "(a^1+b^1+c^1)^2"
    );
    let filtered = of(one(word("a")), vec![word("b")], Vec::new(), 0, 1.0);
    assert!(filtered.downcast_ref::<TextQuery>().is_none());
}

#[test]
fn a_should_that_is_also_a_filter_of_some_of_its_words_becomes_a_must() {
    let two_of_three = || text(&[("a", 1.0), ("b", 1.0), ("q", 1.0)], 2);
    let should = vec![Item::single(two_of_three()), Item::single(word("c"))];
    let done = rewritten(clauses(Vec::new(), vec![two_of_three()], should, 0));
    assert_eq!(shown(&done.must), ["a^1+b^1+q^1"]);
    assert!(done.filter.is_empty());
}
