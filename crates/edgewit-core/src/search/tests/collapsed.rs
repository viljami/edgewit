//! `collapse` over the documents of several segments (ADR 0242), and where Edgewit does not answer as OpenSearch. The
//! compat tests compare the rest (`collapse_groups.rs`).

use rstest::{fixture, rstest};
use serde_json::{Value, json};

use super::{IndexMeta, Items, open, request, search};
use crate::{json_tree, mapping::Mappings};

/// Documents `0` to `299` in three segments, `n` the number of each: `one` has the same value in all but the last
/// document of each segment, `k` one of ten values, `wide` one of its own.
#[fixture]
fn grouped() -> Items {
    let dir = tempfile::tempdir().unwrap();
    let engine = open(dir.path());
    let mut meta = IndexMeta::new("items").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "one": {"type": "keyword"}, "k": {"type": "keyword"}, "wide": {"type": "keyword"}, "n": {"type": "long"},
        "many": {"type": "long"}, "words": {"type": "keyword"}, "b": {"type": "boolean"}, "d": {"type": "date"},
        "ip": {"type": "ip"}, "w": {"type": "wildcard"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let items = Items { dir, engine };
    for n in 0..300 {
        let one = if n % 100 == 99 {
            format!("last {n}")
        } else {
            "same".to_owned()
        };
        let source = json!({"one": one, "k": format!("k{}", n % 10), "wide": format!("w{n:03}"), "n": n,
            "many": [n % 3, 100 + n % 5], "words": [format!("z{}", n % 5), format!("a{}", n % 2)],
            "b": n % 2 == 0, "d": if n < 150 { "2026-01-01" } else { "2026-01-02" },
            "ip": if n < 150 { "10.0.0.1" } else { "::1" }, "w": "x"});
        items.put(&n.to_string(), &source);
        if n % 100 == 99 {
            items.engine.refresh("items").unwrap();
        }
    }
    items
}

/// The number of each hit of `body`, and the value of its group.
fn groups(items: &Items, body: &Value) -> Vec<(String, Value)> {
    let field = body["collapse"]["field"].as_str().unwrap();
    let hits = items.search(body).unwrap().hits;
    let shown = hits.iter().map(|hit| {
        let id = hit["_id"].as_str().unwrap().to_owned();
        (id, hit["fields"][field][0].clone())
    });
    shown.collect()
}

fn pairs(expected: &[(u32, Value)]) -> Vec<(String, Value)> {
    let pairs = expected
        .iter()
        .map(|(n, value)| (n.to_string(), value.clone()));
    pairs.collect()
}

/// More documents of the best group than the hits that a segment keeps do not hide the other groups.
#[rstest]
#[case::by_a_field(json!({"sort": [{"n": "asc"}]}))]
#[case::by_the_order_written(json!({"sort": ["_doc"]}))]
#[case::by_score(json!({}))]
#[case::by_a_constant_score(json!({"query": {"range": {"n": {"gte": 0}}}}))]
fn a_large_group_leaves_room_for_the_others(grouped: Items, #[case] mut body: Value) {
    body["collapse"] = json!({"field": "one"});
    body["size"] = json!(3);
    let expected = [
        (0, json!("same")),
        (99, json!("last 99")),
        (199, json!("last 199")),
    ];
    assert_eq!(groups(&grouped, &body), pairs(&expected));
}

#[rstest]
fn a_group_of_several_segments_has_its_best_hit_once(grouped: Items) {
    let body = json!({"collapse": {"field": "k"}, "sort": [{"n": "desc"}], "from": 8, "size": 5});
    let expected = [(291, json!("k1")), (290, json!("k0"))];
    assert_eq!(groups(&grouped, &body), pairs(&expected));
    assert_eq!(grouped.search(&body).unwrap().total, Some((300, true)));
}

/// The three segments number their texts apart.
#[rstest]
fn values_are_told_apart_across_segments(grouped: Items) {
    let body = json!({"collapse": {"field": "wide"}, "sort": [{"n": "asc"}], "size": 1000});
    let found = groups(&grouped, &body);
    let expected: Vec<_> = (0..300)
        .map(|n| (n.to_string(), json!(format!("w{n:03}"))))
        .collect();
    assert_eq!(found, expected);
}

#[rstest]
fn a_replaced_document_is_in_its_new_group(grouped: Items) {
    grouped.put("5", &json!({"n": 5, "one": "moved"}));
    grouped.put("0", &json!({"n": 0}));
    grouped.engine.refresh("items").unwrap();
    let body = json!({"collapse": {"field": "one"}, "sort": [{"n": "asc"}], "size": 3});
    let expected = [(0, json!(null)), (1, json!("same")), (5, json!("moved"))];
    assert_eq!(groups(&grouped, &body), pairs(&expected));
}

/// OpenSearch fails on a document with several values, and refuses the other types.
#[rstest]
#[case::numbers("many", &[(299, json!(2)), (298, json!(1)), (297, json!(0))])]
#[case::texts("words", &[(299, json!("a1")), (298, json!("a0"))])]
#[case::booleans("b", &[(299, json!(false)), (298, json!(true))])]
#[case::addresses("ip", &[(299, json!("::1")), (149, json!("10.0.0.1"))])]
#[case::wildcards("w", &[(299, json!("x"))])]
#[case::dates("d", &[(299, json!(1_767_312_000_000_i64)), (149, json!(1_767_225_600_000_i64))])]
fn what_opensearch_refuses(grouped: Items, #[case] field: &str, #[case] expected: &[(u32, Value)]) {
    let body = json!({"collapse": {"field": field}, "sort": [{"n": "desc"}]});
    assert_eq!(groups(&grouped, &body), pairs(expected));
}

/// OpenSearch leaves the group without a value out of these pages, and counts fewer documents.
#[rstest]
fn a_page_after_a_value_ends_with_the_documents_without_one(grouped: Items) {
    grouped.put("silent", &json!({"n": 7}));
    grouped.engine.refresh("items").unwrap();
    let body = json!({"collapse": {"field": "k"}, "sort": [{"k": "asc"}], "search_after": ["k8"]});
    let expected = [
        ("9".to_owned(), json!("k9")),
        ("silent".to_owned(), json!(null)),
    ];
    assert_eq!(groups(&grouped, &body), expected);
    assert_eq!(grouped.search(&body).unwrap().total, Some((301, true)));
}

#[rstest]
#[case::numbers("many", json!(2), 100)]
#[case::dates("d", json!(1_767_312_000_000_i64), 150)]
#[case::addresses("ip", json!("::1"), 150)]
#[case::texts("k", json!("k9"), 30)]
fn the_hits_inside_are_those_of_the_group(
    grouped: Items,
    #[case] field: &str,
    #[case] value: Value,
    #[case] count: u64,
) {
    let inner = json!({"name": "i", "size": 1, "sort": [{"n": "desc"}]});
    let body = json!({"collapse": {"field": field, "inner_hits": inner}, "sort": [{"n": "desc"}]});
    let hits = grouped.search(&body).unwrap().hits;
    let found = &hits[0]["inner_hits"]["i"]["hits"];
    assert_eq!(hits[0]["fields"][field][0], value);
    assert_eq!(
        (&found["total"]["value"], &found["hits"][0]["_id"]),
        (&json!(count), &json!("299"))
    );
}

/// The hits inside match the request's query with its scores and the boost of their index, for the group of the
/// documents without a value too.
#[rstest]
fn the_hits_inside_are_scored_as_the_hits(grouped: Items) {
    for n in 300..302 {
        grouped.put(&n.to_string(), &json!({"n": n, "wide": "silent"}));
    }
    grouped.engine.refresh("items").unwrap();
    let query = json!({"constant_score": {"filter": {"terms": {"n": [299, 300]}}, "boost": 3.0}});
    let body = json!({"query": query, "collapse": {"field": "k", "inner_hits": {"name": "i"}},
        "sort": [{"n": "desc"}]});
    let node = json_tree::parse(&body.to_string()).unwrap();
    let mut request = request::search(Some(&node), None, None).unwrap();
    request.narrow.boosts.insert("items".to_owned(), 2.0);
    let hits = search(&grouped.targets(), &request).unwrap().hits;
    let inside = |hit: &Value| {
        let found = &hit["inner_hits"]["i"]["hits"]["hits"];
        let hits = found.as_array().unwrap().iter();
        hits.map(|hit| (hit["_id"].clone(), hit["_score"].clone()))
            .collect::<Vec<_>>()
    };
    let one = |id: &str| vec![(json!(id), json!(6.0))];
    assert_eq!(
        hits.iter().map(inside).collect::<Vec<_>>(),
        [one("300"), one("299")]
    );
}

#[rstest]
fn an_unknown_option_of_the_hits_inside_is_refused(grouped: Items) {
    let body = json!({"collapse": {"field": "k", "inner_hits": {"name": "i", "bogus": 1}}});
    let error = grouped.search(&body).unwrap_err();
    assert!(
        error.reason.ends_with("[inner_hits] unknown field [bogus]"),
        "{}",
        error.reason
    );
}
