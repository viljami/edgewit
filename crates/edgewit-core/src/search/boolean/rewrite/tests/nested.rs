//! `bool`s inside a `bool`: which are inlined, and as what.

use super::{
    super::{super::super::compile::Compiled, Item, SumBool},
    clauses, items, rewritten, shown, showns, word,
};

/// A `bool` of only `must` and `filter` clauses.
fn conjunction(must: Vec<Compiled>, filter: Vec<Compiled>, boost: f32) -> Compiled {
    Box::new(SumBool {
        must,
        filter,
        must_not: vec![word("x")],
        boost,
        ..empty()
    })
}

/// A `bool` without clauses.
fn empty() -> SumBool {
    SumBool {
        must: Vec::new(),
        filter: Vec::new(),
        must_not: Vec::new(),
        should: Vec::new(),
        minimum: 0,
        boost: 1.0,
        is_lone_filter: false,
        is_explained: false,
    }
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
fn a_bool_of_only_shoulds_is_a_disjunction_to_inline() {
    let of = |minimum, boost| -> Compiled {
        Box::new(SumBool {
            should: vec![word("a"), word("b"), word("c")],
            minimum,
            boost,
            ..empty()
        })
    };
    let parts = |query| {
        Item::new(Some(query), None)
            .parts
            .map(|parts| showns(&parts))
    };
    assert_eq!(parts(of(1, 1.0)).unwrap(), ["a^1", "b^1", "c^1"]);
    assert!(parts(of(2, 1.0)).is_none());
    assert!(parts(of(1, 2.0)).is_none());
    assert!(parts(conjunction(vec![word("a")], Vec::new(), 1.0)).is_none());
}

/// A `bool` of only `filter` clauses.
fn filters(filter: Vec<Compiled>) -> Compiled {
    Box::new(SumBool {
        is_lone_filter: filter.len() == 1,
        filter,
        ..empty()
    })
}

#[test]
fn a_nested_bool_of_filters_is_inlined_unless_it_has_one() {
    let must = vec![
        word("a"),
        filters(vec![word("b"), word("c")]),
        filters(vec![word("d")]),
    ];
    let done = rewritten(clauses(items(must), Vec::new(), Vec::new(), 0));
    assert_eq!(done.must.len(), 2);
    assert_eq!(showns(&done.filter), ["b^1", "c^1"]);
}
