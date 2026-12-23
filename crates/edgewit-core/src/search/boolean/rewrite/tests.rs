//! Each of Lucene's rewrites, alone and in turn.

use tantivy::{Term, schema::Field};

use super::{
    super::super::{
        bm25::{Clause, Stats, TextQuery},
        compile::Compiled,
    },
    Clauses, Item, SumBool,
};

const PATH: &str = "body";

fn clause(word: &str, boost: f32) -> Clause {
    Clause {
        others: Vec::new(),
        terms: vec![(Term::from_field_text(Field::from_field_id(0), word), 0)],
        boost,
        idf: 1.0,
        doc_freqs: vec![1],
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
        stats: Stats::default(),
    })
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
    let join = if text.minimum > 1 { "+" } else { "|" };
    words.join(join)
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

fn clauses(must: Vec<Item>, filter: Vec<Compiled>, should: Vec<Item>, minimum: usize) -> Clauses {
    Clauses {
        must,
        filter,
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
            text(&[("c", 2.0), ("d", 2.0)], 2),
        ]),
        Vec::new(),
        items(vec![word("e")]),
        0,
    ));
    assert_eq!(shown(&done.must), ["a^1", "b^1", "c^2+d^2"]);
}

#[test]
fn conjunctions_in_filter_are_inlined_even_boosted() {
    let done = rewritten(clauses(
        items(vec![word("z")]),
        vec![text(&[("c", 2.0), ("d", 2.0)], 2)],
        Vec::new(),
        0,
    ));
    assert_eq!(showns(&done.filter), ["c^2", "d^2"]);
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

/// A `bool` of only `must` and `filter` clauses.
fn conjunction(must: Vec<Compiled>, filter: Vec<Compiled>, boost: f32) -> Compiled {
    Box::new(SumBool {
        must,
        filter,
        must_not: vec![word("x")],
        should: Vec::new(),
        minimum: 0,
        boost,
    })
}

#[test]
fn nested_bools_of_required_words_are_inlined_unless_boosted() {
    let done = rewritten(clauses(
        items(vec![
            conjunction(vec![word("a"), word("b")], vec![word("c")], 1.0),
            conjunction(vec![word("d")], Vec::new(), 2.0),
        ]),
        Vec::new(),
        items(vec![word("e")]),
        0,
    ));
    assert_eq!(done.must.len(), 3);
    assert_eq!(shown(&done.must[..2]), ["a^1", "b^1"]);
    assert_eq!(showns(&done.filter), ["c^1"]);
    assert_eq!(showns(&done.must_not), ["x^1"]);
}

#[test]
fn nested_bools_in_filter_are_inlined_as_filters() {
    let done = rewritten(clauses(
        items(vec![word("z")]),
        vec![conjunction(vec![word("a")], vec![word("b")], 2.0)],
        Vec::new(),
        0,
    ));
    assert_eq!(showns(&done.filter), ["a^1", "b^1"]);
    assert_eq!(showns(&done.must_not), ["x^1"]);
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
