//! `terms` with a Roaring bitmap, in the request or in a document, as OpenSearch 3.10.1 answers it (ADR 0501).
//! <https://docs.opensearch.org/3.10/query-dsl/term/terms/#bitmap-filtering>

use std::fmt::Write;

use insta::assert_snapshot;
use serde_json::{Value, json};

use crate::{
    call::{call, ok},
    index::{delete_index_quietly, put_index, unique_name},
    script_searches::brief,
    script_updates::line,
};

/// 1, 5, 70000, 200000 and 2147483647.
const INTS: &str = "OjAAAAQAAAAAAAEAAQAAAAMAAAD/fwAAKAAAACwAAAAuAAAAMAAAAAEABQBwEUAN//8=";
/// 0 to 65535 as one run, and 70000.
const RUNS: &str = "OzABAP8AAP//AQAAAAEAAAD//wEAcBEAAA==";
/// Five numbers from each of five parts on, so that the bitmap says where its parts are.
const MANY_RUNS: &str = "OzAEAP8AAAQAAQAEAAIABAADAAQABAAEAC0AAAAzAAAAOQAAAD8AAABFAAAAAQAAAAQAAQAAAAQAAQAAAAQAAQAAAAQAAQAAAAQA";
/// No number.
const NO_INTS: &str = "OjAAAAAAAAA=";
/// 1, 3, 70000 and 8589934592, as `Roaring64NavigableMap` writes them.
const LONGS: &str =
    "AgAAAAAAAAAAAAAAOjAAAAIAAAAAAAEAAQAAABgAAAAcAAAAAQADAHARAgAAADowAAABAAAAAAAAABAAAAAAAA==";
/// 0 to 4999 as one run.
const LONG_RUNS: &str = "AQAAAAAAAAAAAAAAOzAAAP8AAIcTAQAAAIcT";
/// No number.
const NO_LONGS: &str = "AAAAAAAAAAA=";
/// [`INTS`] without its last three bytes.
const CUT: &str = "OjAAAAQAAAAAAAEAAQAAAAMAAAD/fwAAKAAAACwAAAAuAAAAMAAAAAEABQBwEUA=";
/// [`LONGS`] without its last three bytes.
const CUT_LONGS: &str =
    "AgAAAAAAAAAAAAAAOjAAAAIAAAAAAAEAAQAAABgAAAAcAAAAAQADAHARAgAAADowAAABAAAAAAAAABAAAA==";
/// The bytes 1 to 8.
const OTHER: &str = "AQIDBAUGBwg=";
/// A part of [`OTHER`].
const OTHER_LONGS: &str = "AQAAAAAAAAAAAAAAAQIDBAUGBwg=";

/// An index whose documents have the same number in fields of several types.
async fn numbers() -> String {
    let index = unique_name("bitmap-terms");
    let kinds = [
        "integer",
        "long",
        "short",
        "byte",
        "double",
        "float",
        "half_float",
        "unsigned_long",
        "keyword",
    ];
    let mut properties: serde_json::Map<_, _> = kinds
        .into_iter()
        .map(|kind| (format!("a_{kind}"), json!({"type": kind})))
        .collect();
    let more = json!({
        "columns": {"type": "integer", "index": false}, "long_columns": {"type": "long", "index": false},
        "points": {"type": "integer", "doc_values": false},
        "neither": {"type": "integer", "index": false, "doc_values": false},
        "other_name": {"type": "alias", "path": "a_integer"},
        "nested": {"type": "nested", "properties": {"n": {"type": "integer"}}},
    });
    properties.extend(more.as_object().unwrap().clone());
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    let body = json!({"settings": settings, "mappings": {"properties": properties}});
    put_index(&index, Some(&body)).await;

    let mut bulk = String::new();
    let mut add = |id: &str, numbers: Value| {
        let mut document = json!({"nested": [{"n": numbers}]});
        for field in ["a_integer", "a_long", "columns", "long_columns", "points"] {
            document[field] = numbers.clone();
        }
        writeln!(bulk, "{}\n{document}", json!({"index": {"_id": id}})).unwrap();
    };
    for number in [0, 1, 2, 5, 70_000, 70_001, 200_000, i32::MAX, -1, i32::MIN] {
        add(&format!("n{number}"), json!(number));
    }
    add("3 and 70000", json!([3, 70_000]));
    add("none", json!([]));
    let large = json!({"a_long": 8_589_934_592_i64, "long_columns": [7, 8_589_934_592_i64]});
    writeln!(bulk, "{{\"index\":{{\"_id\":\"large\"}}}}\n{large}").unwrap();
    ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    index
}

/// An index with bitmaps in its documents.
async fn saved() -> String {
    let index = unique_name("bitmap-terms-saved");
    let mappings = json!({"properties": {"b": {"type": "binary", "store": true}, "source": {"type": "binary"}}});
    let settings = json!({"number_of_shards": 1, "number_of_replicas": 0});
    let body = json!({"settings": settings, "mappings": mappings});
    put_index(&index, Some(&body)).await;
    for (id, document) in [
        ("ints", json!({"b": INTS, "source": INTS})),
        ("longs", json!({"b": LONGS})),
        ("broken", json!({"b": "AAAA"})),
    ] {
        let path = format!("/{index}/_doc/{id}?refresh=true");
        call("PUT", &path, Some(&document.to_string())).await;
    }
    index
}

/// What each of `queries` finds in `index`, in the order of the ids: a line for each.
async fn shown(index: &str, queries: Vec<Value>) -> String {
    let mut shown = String::new();
    for query in queries {
        let body = json!({"query": query, "size": 20, "_source": false}).to_string();
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        let mut found = brief(&answer);
        if let Some(hits) = found["hits"].as_array_mut() {
            hits.sort_by_key(|hit| hit[0].to_string());
        }
        let found = line((status, found)).replace(index, "INDEX");
        writeln!(shown, "{query}\n  {found}").unwrap();
    }
    shown
}

fn within(field: &str, bitmap: &str) -> Value {
    json!({"terms": {field: [bitmap], "value_type": "bitmap"}})
}

#[tokio::test]
async fn a_bitmap_finds_its_numbers() {
    let index = numbers().await;
    let mut queries = Vec::new();
    for field in ["a_integer", "columns", "points", "other_name"] {
        queries.push(within(field, INTS));
        queries.push(within(field, RUNS));
    }
    for field in ["a_long", "long_columns"] {
        queries.push(within(field, LONGS));
        queries.push(within(field, LONG_RUNS));
    }
    queries.extend([
        within("a_integer", MANY_RUNS),
        within("a_integer", NO_INTS),
        within("a_long", NO_LONGS),
        within("nested.n", INTS),
        within("missing", INTS),
        within("a_keyword", INTS),
        json!({"nested": {"path": "nested", "query": within("nested.n", INTS)}}),
        json!({"nested": {"path": "nested", "query": within("nested.n", RUNS)}}),
        json!({"bool": {"must_not": [within("a_integer", INTS)]}}),
        json!({"bool": {"must": [within("a_integer", INTS)], "filter": [within("a_long", LONGS)]}}),
        json!({"terms": {"a_integer": [INTS], "value_type": "Bitmap", "boost": 3}}),
        json!({"terms": {"value_type": "bitmap", "a_integer": [RUNS], "_name": "saved"}}),
        json!({"terms": {"a_integer": [1], "value_type": "DEFAULT"}}),
    ]);
    let shown = shown(&index, queries).await;
    delete_index_quietly(&index).await;

    assert_snapshot!("bitmaps_that_find_numbers", shown);
}

#[tokio::test]
async fn what_is_no_bitmap_is_refused() {
    let index = numbers().await;
    let mut queries: Vec<_> = [
        "a_short",
        "a_byte",
        "a_double",
        "a_float",
        "a_half_float",
        "a_unsigned_long",
        "neither",
    ]
    .into_iter()
    .map(|field| within(field, INTS))
    .collect();
    for bitmap in ["", "%%%", "A", "AAA=A", "AAAA", CUT, OTHER, LONGS] {
        queries.push(within("a_integer", bitmap));
    }
    for bitmap in ["AAAA", CUT_LONGS, OTHER_LONGS, INTS] {
        queries.push(within("a_long", bitmap));
    }
    for values in [
        json!([]),
        json!([INTS, INTS]),
        json!([1]),
        json!([true]),
        json!([{"a": INTS}]),
    ] {
        queries.push(json!({"terms": {"a_integer": values, "value_type": "bitmap"}}));
    }
    for kind in [
        json!("zz"),
        json!(null),
        json!(3),
        json!(true),
        json!(["bitmap"]),
    ] {
        queries.push(json!({"terms": {"a_integer": [1], "value_type": kind}}));
    }
    let shown = shown(&index, queries).await;
    delete_index_quietly(&index).await;

    assert_snapshot!("refused_bitmaps", shown);
}

#[tokio::test]
async fn a_bitmap_is_in_a_document() {
    let (index, saved) = (numbers().await, saved().await);
    let of = |field: &str, lookup: Value| {
        let mut lookup = lookup;
        lookup["index"] = json!(saved);
        lookup["path"] = lookup.get("path").cloned().unwrap_or(json!("b"));
        json!({"terms": {field: lookup, "value_type": "bitmap"}})
    };
    let by_query = json!({"ids": {"values": ["ints"]}});
    let shown = shown(
        &index,
        vec![
            of("a_integer", json!({"id": "ints", "store": true})),
            of("a_long", json!({"id": "longs", "store": true})),
            of("a_long", json!({"id": "ints", "store": true})),
            of("a_integer", json!({"id": "broken", "store": true})),
            of("a_integer", json!({"id": "ints"})),
            of(
                "a_integer",
                json!({"id": "ints", "store": false, "path": "source"}),
            ),
            of("a_integer", json!({"query": by_query, "store": true})),
            of("a_integer", json!({"query": by_query})),
        ],
    )
    .await
    .replace(&saved, "SAVED");
    delete_index_quietly(&index).await;
    delete_index_quietly(&saved).await;

    assert_snapshot!("bitmaps_in_documents", shown);
}
