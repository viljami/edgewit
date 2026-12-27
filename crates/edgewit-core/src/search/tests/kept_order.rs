//! Searches of an index with `index.sort` (ADR 0273) find what they find in one without it, and stop after their first hits.

use super::*;
use crate::settings::IndexSettings;

const DOCS: usize = 240;

/// The document `n`: few different values, so that many are equal, and some that are missing or several.
fn document(n: usize) -> Value {
    let mut source =
        json!({"all": n, "n": (n * 7) % 5, "f": f64::from(u8::try_from(n % 3).unwrap()) - 1.0});
    if !n.is_multiple_of(4) {
        source["k"] = json!(["b", "a\0", "a", "", "é"][(n * 3) % 5]);
    }
    match n % 6 {
        0 => source["n"] = json!([(n * 11) % 4, 9]),
        1 => source["n"] = Value::Null,
        _ => {}
    }
    source
}

/// An index of three segments and some documents that were written twice, ordered as `sort` says.
fn index(sort: &Value, shards: u32) -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    let settings = json!({"index": {"number_of_shards": shards, "sort": sort}});
    meta.settings = IndexSettings::parse(&settings).unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "all": {"type": "long"}, "n": {"type": "integer"}, "f": {"type": "float"}, "k": {"type": "keyword"}
    }}))
    .unwrap();
    meta.mappings.order = meta.settings.order().unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for n in 0..DOCS {
        items.put(&n.to_string(), &document(n));
        if n % 80 == 79 {
            items.put(&(n / 2).to_string(), &document(n / 2));
            items.engine.refresh("items").unwrap();
        }
    }
    items
}

/// The keys of the hits, and the total.
fn keys(items: &Items, body: &Value) -> (Vec<Value>, Option<(u64, bool)>) {
    let found = items.search(body).unwrap();
    let keys = found.hits.iter().map(|hit| hit["sort"].clone()).collect();
    (keys, found.total)
}

#[rstest]
#[case::number(json!({"field": "n"}), json!([{"n": "asc"}]), json!([2]))]
#[case::number_descending(json!({"field": "n", "order": "desc"}), json!([{"n": "desc"}]), json!([3]))]
#[case::fraction(json!({"field": "f", "order": "desc"}), json!([{"f": "desc"}]), json!([0.0]))]
#[case::text(json!({"field": "k"}), json!([{"k": "asc"}]), json!(["a"]))]
#[case::text_first(
    json!({"field": "k", "order": "desc", "missing": "_first"}),
    json!([{"k": {"order": "desc", "missing": "_first"}}]),
    json!(["b"])
)]
#[case::two(
    json!({"field": ["k", "n"], "order": ["desc", "asc"], "mode": ["max", "max"]}),
    json!([{"k": "desc"}, {"n": {"order": "asc", "mode": "max"}}]),
    json!(["a", 3])
)]
#[case::start(json!({"field": ["k", "n", "f"]}), json!([{"k": "asc"}, {"n": "asc"}]), json!(["a", 1]))]
fn the_same_hits_as_without_an_order(
    #[case] order: Value,
    #[case] sort: Value,
    #[case] after: Value,
    #[values(1, 3)] shards: u32,
) {
    let (ordered, plain) = (index(&order, shards), index(&json!({}), shards));
    let few = json!({"range": {"all": {"gte": 50, "lt": 200}}});
    let compare = || {
        for (query, size, from) in [
            (json!({"match_all": {}}), 7, 0),
            (few.clone(), 300, 0),
            (few.clone(), 5, 20),
        ] {
            let body = json!({"query": query, "size": size, "from": from, "sort": sort, "track_total_hits": true});
            assert_eq!(keys(&ordered, &body), keys(&plain, &body), "{body}");
        }
        let body =
            json!({"size": 40, "sort": sort, "search_after": after, "track_total_hits": true});
        assert_eq!(keys(&ordered, &body), keys(&plain, &body), "{body}");

        // The total is a lower bound past the limit, once the hits are there.
        let body = json!({"size": 4, "sort": sort, "track_total_hits": 9});
        let ((found, total), (expected, _)) = (keys(&ordered, &body), keys(&plain, &body));
        assert_eq!((found, total), (expected, Some((9, false))));
    };
    compare();
    ordered.engine.force_merge("items", 1).unwrap();
    compare();

    let Items { dir, engine } = ordered;
    drop(engine);
    let ordered = Items {
        engine: open(dir.path()),
        dir,
    };
    let body = json!({"size": 300, "sort": sort});
    assert_eq!(keys(&ordered, &body), keys(&plain, &body));
}

/// `ids` of a search without a sort, which finds documents as the index keeps them.
#[rstest]
#[case::by_number(json!({"field": "all", "order": "desc"}))]
#[case::by_two(json!({"field": ["all", "k"], "order": ["desc", "asc"]}))]
fn documents_are_found_in_the_order_of_the_index(#[case] order: Value) {
    let items = index(&order, 1);
    items.engine.force_merge("items", 1).unwrap();
    let expected: Vec<String> = (0..DOCS).rev().map(|n| n.to_string()).collect();
    assert_eq!(items.ids(&json!({"size": DOCS})), expected);
    let body = json!({"size": DOCS, "sort": ["_doc"]});
    assert_eq!(items.ids(&body), expected);
}

/// Hits that are equal come from the segment that was written first.
#[test]
fn segments_stay_in_the_order_they_were_written() {
    let items = index(&json!({"field": "f", "order": "desc"}), 1);
    items.put("late", &json!({"f": 7.0}));
    items.engine.refresh("items").unwrap();
    let ids = items.ids(&json!({"size": DOCS + 1}));
    assert_eq!(ids.last().unwrap(), "late");
    assert_eq!(ids[0], "2");
}

/// How many matches a search of one segment, with `sort`, looks at for its first 5 hits and a total up to 9.
fn read(order: &Value, sort: &Value) -> u64 {
    let items = index(order, 1);
    items.engine.force_merge("items", 1).unwrap();
    let body = json!({"size": 5, "sort": sort, "track_total_hits": 9});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let request = request::search(Some(&node), None, None).unwrap();
    let (shards, _) = partial::shard_phase(&items.targets(), &request).unwrap();
    shards[0].total.count
}

#[rstest]
#[case::the_same(json!([{"k": "asc"}, {"n": "desc"}]))]
#[case::the_start(json!([{"k": "asc"}]))]
#[case::by_place(json!([{"k": "asc"}, "_doc"]))]
fn a_sort_in_the_order_of_the_index_stops_early(#[case] sort: Value) {
    let order = json!({"field": ["k", "n"], "order": ["asc", "desc"]});
    assert_eq!(read(&order, &sort), 10);
}

#[rstest]
#[case::no_order(json!({}), json!([{"k": "asc"}]))]
#[case::other_way(json!({"field": "k"}), json!([{"k": "desc"}]))]
#[case::other_field(json!({"field": "k"}), json!([{"k": "asc"}, {"n": "asc"}]))]
#[case::other_first(json!({"field": ["n", "k"]}), json!([{"k": "asc"}]))]
#[case::other_missing(json!({"field": "k"}), json!([{"k": {"order": "asc", "missing": "_first"}}]))]
#[case::other_missing_number(json!({"field": ["k", "n"]}), json!([{"k": "asc"}, {"n": {"order": "asc", "missing": "_first"}}]))]
#[case::other_mode(json!({"field": "k"}), json!([{"k": {"order": "asc", "mode": "max"}}]))]
#[case::last_written_first(json!({"field": "k"}), json!([{"k": "asc"}, {"_doc": "desc"}]))]
#[case::by_place_backwards(json!({}), json!([{"_doc": "desc"}]))]
fn other_sorts_read_every_match(#[case] order: Value, #[case] sort: Value) {
    assert_eq!(read(&order, &sort), 240);
}

#[rstest]
#[case::place(json!(["_doc"]))]
#[case::shard_and_place(json!(["_shard_doc"]))]
#[case::equal_scores(json!(["_score"]))]
fn a_sort_by_place_stops_early(#[case] sort: Value) {
    assert_eq!(read(&json!({}), &sort), 10);
}
