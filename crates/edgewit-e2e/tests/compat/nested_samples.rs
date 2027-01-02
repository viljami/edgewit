//! `significant_terms`, `significant_text`, `sampler` and `diversified_sampler` on `nested` objects, and in an index
//! that has some (ADR 0508).

use insta::assert_json_snapshot;
use reqwest::StatusCode;
use serde_json::{Map, Value, json};

use crate::{
    bucket_aggs::with,
    call::ok,
    filter_aggs::aggregated,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Sixty orders of customers of a region, each with one to four lines, which have up to two notes. Lines of the region
/// `a` have colours of their own.
async fn orders() -> String {
    let index = unique_name("nested-samples");
    let keyword = json!({"type": "keyword"});
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0, "refresh_interval": -1, "index.hidden": true},
        "mappings": {"properties": {
            "region": keyword, "rank": {"type": "integer"},
            "lines": {"type": "nested", "properties": {
                "colour": keyword, "count": {"type": "integer"}, "about": {"type": "text"},
                "code": {"type": "keyword", "index": true},
                "notes": {"type": "nested", "properties": {"by": keyword}},
            }},
            "tags": {"type": "nested", "include_in_parent": true, "properties": {"name": keyword}},
        }},
    });
    let created = put_index(&index, Some(&body)).await;
    assert_eq!(created.status(), StatusCode::OK);
    let mut bulk = Vec::new();
    for i in 0..60_usize {
        let region = ["a", "b", "c"][i * 7 % 3];
        let colours = if region == "a" {
            ["red", "blue", "green"]
        } else {
            ["blue", "green", "black"]
        };
        let line = |n: usize| {
            let notes = (0..(i + n) % 3).map(|m| json!({"by": (["ann", "bob"][(i + m) % 2])}));
            json!({
                "colour": colours[(i * 5 + n * n) % 3], "count": (i * i + n * 7) % 5,
                "about": (["big box", "small box", "glass box"][(i * i + n * 2) % 7 % 3]),
                "notes": notes.collect::<Vec<_>>(),
            })
        };
        let lines: Vec<Value> = (0..=i * 11 % 4).map(line).collect();
        let tags: Vec<Value> = (0..i % 3)
            .map(|n| json!({"name": (["new", region][n])}))
            .collect();
        let order = json!({"region": region, "rank": i * 13 % 7 + 1, "lines": lines, "tags": tags});
        bulk.push(format!(
            "{}\n{order}\n",
            json!({"index": {"_id": i.to_string()}})
        ));
    }
    ok(
        "POST",
        &format!("/{index}/_bulk?refresh=true"),
        Some(&bulk.concat()),
    )
    .await;
    index
}

/// What each of `cases` answers for `query`.
async fn answers<const N: usize>(query: Value, cases: [(&str, Value); N]) -> Value {
    let index = orders().await;
    let mut shown = Map::new();
    for (name, aggs) in cases {
        shown.insert(name.to_owned(), aggregated(&index, &query, &aggs).await);
    }
    delete_index_quietly(&index).await;
    shown.into()
}

/// `aggs` on the lines.
fn on_lines(aggs: Value) -> Value {
    with("nested", json!({"path": "lines"}), aggs)
}

/// The significant values of `field`, all of them.
fn significant(field: &str) -> Value {
    filtered(field, None)
}

fn filtered(field: &str, background: Option<Value>) -> Value {
    let mut body = json!({"field": field, "min_doc_count": 1});
    if let Some(background) = background {
        body["background_filter"] = background;
    }
    json!({"s": {"significant_terms": body}})
}

fn of_region_a() -> Value {
    json!({"term": {"region": "a"}})
}

/// The background has every document and every object of the index, whatever the aggregation runs on.
#[tokio::test]
async fn significant_values_of_objects() {
    let colours = significant("lines.colour");
    let back = |aggs: Value| on_lines(with("reverse_nested", json!({}), aggs));
    let by_count = with("terms", json!({"field": "lines.count"}), colours.clone());
    let of_few = with("sampler", json!({"shard_size": 9}), colours.clone());
    let notes = with(
        "nested",
        json!({"path": "lines.notes"}),
        significant("lines.notes.by"),
    );
    let rare = json!({"s": {"significant_terms": {"field": "lines.colour", "min_doc_count": 0, "shard_min_doc_count": 0}}});
    let shown = answers(
        of_region_a(),
        [
            ("words", on_lines(colours.clone())),
            ("numbers", on_lines(significant("lines.count"))),
            ("none needed", on_lines(rare)),
            ("in each bucket", on_lines(by_count)),
            ("of a sample of objects", on_lines(of_few)),
            (
                "of a sample of documents",
                with("sampler", json!({"shard_size": 5}), on_lines(colours)),
            ),
            ("of objects in objects", on_lines(notes)),
            ("of the documents", significant("region")),
            ("of the documents again", back(significant("region"))),
            ("of what the documents have too", significant("tags.name")),
            (
                "and the objects",
                with("nested", json!({"path": "tags"}), significant("tags.name")),
            ),
            (
                "of a field that objects lack",
                on_lines(significant("region")),
            ),
        ],
    );
    assert_json_snapshot!(shown.await);
}

/// A filter of the background finds objects by their fields, and documents by theirs.
#[tokio::test]
async fn a_background_of_objects() {
    let lines = |background: Value| on_lines(filtered("lines.colour", Some(background)));
    let in_lines = json!({"nested": {"path": "lines", "query": {"term": {"lines.count": 2}}}});
    let shown = answers(
        of_region_a(),
        [
            ("everything", lines(json!({"match_all": {}}))),
            ("lines", lines(json!({"term": {"lines.count": 2}}))),
            ("documents", lines(json!({"term": {"region": "b"}}))),
            ("documents by their lines", lines(in_lines.clone())),
            (
                "either",
                lines(
                    json!({"bool": {"should": [in_lines, {"range": {"lines.count": {"gte": 3}}}]}}),
                ),
            ),
            (
                "of documents",
                filtered("region", Some(json!({"terms": {"region": ["a", "b"]}}))),
            ),
        ],
    );
    assert_json_snapshot!(shown.await);
}

/// Objects have no `_source` to read words from; their documents have.
#[tokio::test]
async fn significant_words_of_objects() {
    let words =
        |field: &str| json!({"s": {"significant_text": {"field": field, "min_doc_count": 1}}});
    let shown = answers(
        of_region_a(),
        [
            ("of objects", on_lines(words("lines.about"))),
            ("of documents", words("lines.about")),
            (
                "of documents again",
                on_lines(with("reverse_nested", json!({}), words("region"))),
            ),
        ],
    );
    assert_json_snapshot!(shown.await);
}

/// Objects have the score of their document, and among equals the first ones are chosen.
#[tokio::test]
async fn samples_of_objects() {
    let inside = || {
        json!({
            "counts": {"sum": {"field": "lines.count"}},
            "colours": {"terms": {"field": "lines.colour"}},
            "back": {"reverse_nested": {}, "aggs": {"ids": {"terms": {"field": "_id", "size": 20}}}},
            "notes": {"nested": {"path": "lines.notes"}, "aggs": {"by": {"terms": {"field": "lines.notes.by"}}}},
        })
    };
    let sample = |size: u32| with("sampler", json!({"shard_size": size}), inside());
    let each = |body: Value| with("diversified_sampler", body, inside());
    let ids = json!({"ids": {"terms": {"field": "_id", "size": 20}}});
    let notes = json!({
        "by": {"terms": {"field": "lines.notes.by"}},
        "lines": {"reverse_nested": {"path": "lines"}, "aggs": {"counts": {"sum": {"field": "lines.count"}}}},
    });
    let shown = answers(
        json!({"function_score": {"query": {"match_all": {}}, "field_value_factor": {"field": "rank"}, "boost_mode": "replace"}}),
        [
            ("three", on_lines(sample(3))),
            ("ten", on_lines(sample(10))),
            ("all", on_lines(sample(1000))),
            (
                "one of each colour",
                on_lines(each(json!({"field": "lines.colour", "shard_size": 5}))),
            ),
            (
                "two of each count",
                on_lines(each(
                    json!({"field": "lines.count", "shard_size": 7, "max_docs_per_value": 2}),
                )),
            ),
            (
                "in each bucket",
                on_lines(with("terms", json!({"field": "lines.colour"}), sample(2))),
            ),
            (
                "of a filter",
                on_lines(with(
                    "filter",
                    json!({"term": {"lines.count": 4}}),
                    sample(4),
                )),
            ),
            (
                "in another sample",
                on_lines(with(
                    "sampler",
                    json!({"shard_size": 12}),
                    each(json!({"field": "lines.count"})),
                )),
            ),
            (
                "of objects in objects",
                on_lines(with(
                    "nested",
                    json!({"path": "lines.notes"}),
                    with("sampler", json!({"shard_size": 6}), notes),
                )),
            ),
            (
                "of documents again",
                on_lines(with(
                    "reverse_nested",
                    json!({}),
                    with("sampler", json!({"shard_size": 3}), ids),
                )),
            ),
            (
                "of a field that is not there",
                on_lines(each(json!({"field": "lines.none"}))),
            ),
            (
                "of objects that are not there",
                with("nested", json!({"path": "none"}), sample(3)),
            ),
        ],
    );
    assert_json_snapshot!(shown.await);
}
