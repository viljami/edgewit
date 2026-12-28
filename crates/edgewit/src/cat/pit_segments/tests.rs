use rstest::rstest;

use super::{Pinned, PinnedCopy, copies_of, named};

fn pinned(node: &str, number: u64, pit: Option<&str>, copies: &[(&str, u32)]) -> Pinned {
    let copies = copies.iter().map(|(index, shard)| PinnedCopy {
        index: (*index).to_owned(),
        uuid: String::new(),
        shard: *shard,
        segments: Vec::new(),
    });
    Pinned {
        node: node.to_owned(),
        number,
        pit: pit.map(str::to_owned),
        parts: Vec::new(),
        copies: copies.collect(),
    }
}

/// `a` is on two nodes, each with a context that another point in time has too; `b` lost the node of its part.
#[rstest]
#[case::one("a", &[("n1", "logs", 0), ("n2", "logs", 1), ("n1", "people", 0)])]
#[case::of_a_node_that_left("b", &[])]
#[case::here("c", &[("n1", "logs", 0)])]
#[case::none("d", &[])]
fn the_parts_of_a_point_in_time_are_found_on_their_nodes(
    #[case] asked: &str,
    #[case] expected: &[(&str, &str, u32)],
) {
    let mut a = pinned("n1", 1, Some("a"), &[]);
    a.parts = vec![("n1".to_owned(), 7), ("n2".to_owned(), 7)];
    let mut b = pinned("n2", 1, Some("b"), &[]);
    b.parts = vec![("n3".to_owned(), 7)];
    let all = [
        a,
        b,
        pinned("n1", 7, None, &[("people", 0), ("logs", 0)]),
        pinned("n2", 7, None, &[("logs", 1)]),
        pinned("n1", 8, Some("c"), &[("logs", 0)]),
    ];

    let found = copies_of(&all, |id| id == asked).into_iter();
    let found: Vec<(&str, &str, u32)> = found
        .map(|(node, copy)| (node, copy.index.as_str(), copy.shard))
        .collect();

    assert_eq!(found, expected);
}

#[rstest]
#[case::nothing("", &[])]
#[case::one(r#"{"pit_id": "a"}"#, &["a"])]
#[case::several(r#"{"pit_id": ["a", 1, true]}"#, &["a", "1", "true"])]
fn ids_are_read_as_text(#[case] body: &str, #[case] ids: &[&str]) {
    let named = named(body.as_bytes()).unwrap_or_default();

    assert_eq!(named, ids);
}
