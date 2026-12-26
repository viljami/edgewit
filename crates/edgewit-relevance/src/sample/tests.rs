use super::{top, weighted};

fn queries() -> Vec<(String, u64)> {
    [("hat", 1), ("shoe", 3), ("tie", 1), ("bag", 2)]
        .map(|(query, count)| (query.to_owned(), count))
        .into()
}

#[test]
fn the_most_searched_queries() {
    assert_eq!(top(queries(), 3), ["shoe", "bag", "hat"]);
    assert_eq!(top(queries(), 9), ["shoe", "bag", "hat", "tie"]);
}

#[test]
fn a_query_is_as_likely_as_it_was_searched() {
    let first = |at: u64| weighted(queries(), 1, |_| at).join("");
    let picked: Vec<String> = (0..7).map(first).collect();
    assert_eq!(picked, ["hat", "shoe", "shoe", "shoe", "tie", "bag", "bag"]);
}

#[test]
fn no_query_is_picked_twice() {
    let mut totals = Vec::new();
    let mut picked = weighted(queries(), 9, |total| {
        totals.push(total);
        total - 1
    });
    picked.sort();
    assert_eq!(picked, ["bag", "hat", "shoe", "tie"]);
    assert_eq!(totals, [7, 5, 4, 1]);
    assert!(weighted(Vec::new(), 3, |_| 0).is_empty());
    assert_eq!(weighted(queries(), 2, |_| 0).len(), 2);
}
