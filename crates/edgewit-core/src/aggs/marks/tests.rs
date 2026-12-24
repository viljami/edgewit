use std::sync::Arc;

use rstest::rstest;
use serde_json::{Value, json};

use super::{Marks, bits};
use crate::aggs::tests::{COUNT, many, search_many};

/// A block of 200 documents: the numbers from `first`, `step` apart.
fn block(first: u32, step: u32) -> Vec<u32> {
    (0..200).map(|n| first + n * step).collect()
}

#[rstest]
#[case::without_gaps(1)]
#[case::with_gaps(3)]
fn documents_are_found_and_shared(#[case] step: u32) {
    let docs = block(1_000, step);
    let even = bits(&docs, |doc| ((doc - 1_000) / step).is_multiple_of(2));
    let marks = Marks::new(&Arc::from(&*docs), vec![even]);

    let some: Vec<u32> = [3, 64, 66, 127, 130].map(|n| docs[n]).to_vec();
    for some in [&some[..], &some[1..2], &docs] {
        let places = marks.places(some).unwrap();
        assert_eq!(places.count(), some.len());
        assert_eq!(marks.docs(&places), some);
        let meets = |doc: &u32| ((doc - 1_000) / step).is_multiple_of(2);
        let (yes, no): (Vec<u32>, Vec<u32>) = some.iter().partition(|doc| meets(doc));
        let met = &marks.each(&places)[0];
        assert_eq!(marks.docs(met), yes);
        assert_eq!(marks.docs(&places.that(&marks.met[0], false)), no);
        assert_eq!(met.and(&places).count(), yes.len());
        assert_eq!(met.shared(&places), yes.len());
    }
}

#[rstest]
#[case::none(&[])]
#[case::before(&[999, 1_000])]
#[case::after(&[1_000, 2_000])]
#[case::between(&[1_000, 1_001, 1_003])]
fn documents_of_another_block_have_no_places(#[case] docs: &[u32]) {
    let marks = Marks::new(&Arc::from(block(1_000, 3)), Vec::new());
    assert!(marks.places(docs).is_none());
}

/// Ranges and filters inside filters that overlap: every bucket after the first reads the bits of the block.
#[test]
fn overlapping_buckets_hold_their_documents() {
    let (_dir, engine) = many(COUNT);
    let from = |field: &str, from: i64| json!({"range": {field: {"gte": from}}});
    let sum = json!({"s": {"sum": {"field": "n"}}});
    let ranges = json!([{"from": 100, "to": 4_000}, {"from": 2_000}, {"to": 1}]);
    let inside = json!({
        "ranges": {"range": {"field": "n", "ranges": ranges, "keyed": false}, "aggs": sum},
        "counts": {"range": {"field": "n", "ranges": ranges}},
        "filters": {"filters": {"filters": [from("n", 1_000), from("m", 2)], "other_bucket": true}, "aggs": sum},
        "pairs": {"adjacency_matrix": {"filters": {"a": from("n", 1_000), "b": from("m", 2)}}, "aggs": sum},
    });
    let filters: Vec<Value> = (0..5).map(|m| from("m", m)).collect();
    let body = json!({"size": 0, "aggs": {"a": {"filters": {"filters": filters}, "aggs": inside}}});

    let (_, got) = search_many(&engine, &body);

    for m in 0..5 {
        let bucket = &got["a"]["buckets"][usize::try_from(m).unwrap()];
        let shown = |name: &str| -> Vec<(Value, Value)> {
            let buckets = bucket[name]["buckets"].as_array().unwrap().iter();
            buckets
                .map(|one| (one["doc_count"].clone(), one["s"]["value"].clone()))
                .collect()
        };
        let of = |test: &dyn Fn(i64) -> bool| -> (Value, Value) {
            let found = (0..COUNT).filter(|n| n % 7 != 0 && n % 5 >= m && test(*n));
            let found: Vec<i64> = found.collect();
            let sum = f64::from(i32::try_from(found.iter().sum::<i64>()).unwrap());
            (json!(found.len()), json!(sum))
        };
        let ranges = [
            of(&|n| n < 1),
            of(&|n| (100..4_000).contains(&n)),
            of(&|n| n >= 2_000),
        ];
        assert_eq!(shown("ranges"), ranges, "from {m}");
        let counts = shown("counts").into_iter().map(|(count, _)| count);
        assert!(
            counts.eq(ranges.into_iter().map(|(count, _)| count)),
            "from {m}"
        );
        let (late, high) = (|n: i64| n >= 1_000, |n: i64| n % 5 >= 2);
        let rest = of(&|n| !late(n) && !high(n));
        assert_eq!(shown("filters"), [of(&late), of(&high), rest], "from {m}");
        let both = of(&|n| late(n) && high(n));
        assert_eq!(shown("pairs"), [of(&late), both, of(&high)], "from {m}");
    }
}
