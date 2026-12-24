//! `nested` in an entry of `sort` (ADR 0230).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/#sorting-nested-objects>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// Six documents, numbered in `n`, with the offers of shops: none, one, or several, some without a price, and one of
/// them with two prices.
async fn offers(name: &str) -> Transcript {
    let stock = json!({"type": "nested", "properties": {
        "size": {"type": "keyword"},
        "count": {"type": "integer"},
    }});
    let mut t = Transcript::create(
        name,
        &json!({"mappings": {"properties": {
            "n": {"type": "long"},
            "box": {"properties": {"x": {"type": "long"}}},
            "offers": {"type": "nested", "properties": {
                "shop": {"type": "keyword"},
                "price": {"type": "double"},
                "rank": {"type": "integer"},
                "at": {"type": "geo_point"},
                "since": {"type": "date"},
                "address": {"type": "ip"},
                "stock": stock,
            }},
        }}}),
    )
    .await;
    let documents = [
        json!({"offers": [
            {"shop": "x", "price": 10, "rank": 1, "at": "1,1", "since": "2024-01-01", "address": "10.0.0.9",
             "stock": [{"size": "s", "count": 3}, {"size": "l", "count": 9}]},
            {"shop": "y", "price": 2, "rank": 9, "at": "50,50", "since": "2023-01-01", "address": "10.0.0.10",
             "stock": [{"size": "s", "count": 100}]},
        ]}),
        json!({"offers": {"shop": "x", "price": [4, 6], "rank": 4, "at": ["2,2", "60,60"], "since": "2025-01-01",
             "stock": {"size": "l", "count": 1}}}),
        json!({"offers": [{"price": 1, "shop": "z"}, {"shop": "x", "rank": 2},
             {"price": 3, "shop": "x", "rank": 20, "stock": [{"size": "s"}]}]}),
        json!({}),
        json!({"offers": [{"shop": "y", "price": 7, "rank": 3, "at": "1.5,1.5"}]}),
        json!({"offers": [{"shop": "x", "price": 5, "rank": 5}, {"shop": "x", "price": 5, "rank": 5}]}),
    ];
    for (n, mut document) in (1..).zip(documents) {
        document["n"] = json!(n);
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

/// What each search answers.
async fn answers(name: &str, searches: &[Value]) -> Value {
    let mut t = offers(name).await;
    let path = "/{index}/_search?filter_path=hits.hits._id,hits.hits.sort,hits.hits.inner_hits.*.hits.hits.sort,aggregations.*.hits.hits.sort,error.root_cause.type,error.root_cause.reason,error.caused_by.reason";
    for search in searches {
        t.send("POST", path, Some(&search.to_string())).await;
    }
    t.finish().await
}

/// A search sorted by `field` as `entry` says, and by `n`.
fn by(field: &str, entry: &Value) -> Value {
    json!({"sort": [{field: entry}, "n"]})
}

fn shop(name: &str) -> Value {
    json!({"term": {"offers.shop": name}})
}

#[tokio::test]
async fn values_of_the_objects_that_match() {
    let from = |shop: &str| json!({"path": "offers", "filter": self::shop(shop)});
    let searches = [
        by("offers.price", &json!({"nested": {"path": "offers"}})),
        by("offers.price", &json!({"nested": from("x")})),
        by(
            "offers.price",
            &json!({"nested": from("x"), "order": "desc"}),
        ),
        by(
            "offers.price",
            &json!({"nested": from("y"), "missing": "_first"}),
        ),
        by("offers.price", &json!({"nested": from("y"), "missing": 5})),
        by(
            "offers.shop",
            &json!({"nested": {"path": "offers", "filter": {"range": {"offers.price": {"lte": 4}}}}}),
        ),
        by(
            "offers.since",
            &json!({"nested": from("x"), "order": "desc"}),
        ),
        by("offers.address", &json!({"nested": from("y")})),
        by(
            "offers.rank",
            &json!({"nested": from("x"), "numeric_type": "double"}),
        ),
        by(
            "offers.price",
            &json!({"nested": {"path": "offers", "filter": {"match_none": {}}}}),
        ),
        by(
            "offers.price",
            &json!({"nested": {"path": "offers", "filter": {"bool": {"must_not": shop("x")}}}}),
        ),
        by(
            "offers.price",
            &json!({"nested": {"path": "offers", "filter": {"term": {"n": 1}}}}),
        ),
        by(
            "offers.price",
            &json!({"nested_path": "offers", "nested_filter": shop("x")}),
        ),
        by(
            "offers.gone",
            &json!({"nested": {"path": "offers"}, "unmapped_type": "long"}),
        ),
    ];
    assert_json_snapshot!(answers("nested-sort", &searches).await);
}

#[tokio::test]
async fn several_values_and_the_first_objects() {
    let mut searches = Vec::new();
    for mode in ["min", "max", "sum", "avg"] {
        for field in ["offers.price", "offers.rank"] {
            searches.push(by(
                field,
                &json!({"mode": mode, "nested": {"path": "offers"}}),
            ));
            let nested = json!({"path": "offers", "filter": shop("x")});
            searches.push(by(field, &json!({"mode": mode, "nested": nested})));
        }
    }
    for most in [json!(0), json!(1), json!(2), json!(-1), json!("1")] {
        let nested = json!({"path": "offers", "max_children": most});
        searches.push(by(
            "offers.rank",
            &json!({"order": "desc", "nested": nested}),
        ));
    }
    assert_json_snapshot!(answers("nested-sort-modes", &searches).await);
}

#[tokio::test]
async fn objects_in_objects() {
    let small = json!({"term": {"offers.stock.size": "s"}});
    let stock = json!({"path": "offers.stock"});
    let small = json!({"path": "offers.stock", "filter": small});
    let count = |nested: Value| by("offers.stock.count", &json!({"nested": nested}));
    let searches = [
        count(stock.clone()),
        count(small.clone()),
        count(json!({"path": "offers"})),
        count(json!({"path": "offers", "nested": stock})),
        count(json!({"path": "offers", "filter": shop("y"), "nested": stock})),
        count(json!({"path": "offers", "filter": shop("x"), "nested": small})),
        count(json!({"path": "offers", "max_children": 1, "nested": stock})),
        count(json!({"path": "offers.stock", "nested": {"path": "offers"}})),
        count(json!({"path": "offers.stock", "filter": shop("x")})),
        by("offers.price", &json!({"nested": stock})),
        by(
            "offers.price",
            &json!({"nested": {"path": "offers", "filter": {"nested": {
            "path": "offers.stock", "query": {"term": {"offers.stock.size": "l"}}}}}}),
        ),
        by("n", &json!({"nested": {"path": "offers"}})),
    ];
    assert_json_snapshot!(answers("nested-sort-deep", &searches).await);
}

#[tokio::test]
async fn distances_of_objects() {
    let from = |given: Value| {
        let mut entry = json!({"offers.at": "1,1", "unit": "km"});
        for (name, value) in given.as_object().unwrap() {
            entry[name] = value.clone();
        }
        by("_geo_distance", &entry)
    };
    let searches = [
        from(json!({"nested": {"path": "offers"}})),
        from(json!({"nested": {"path": "offers", "filter": shop("y")}})),
        from(json!({"nested": {"path": "offers", "max_children": 1}, "order": "desc"})),
        from(json!({"nested": {"path": "offers"}, "mode": "avg"})),
        from(json!({"nested_path": "offers", "nested_filter": shop("x")})),
        from(json!({"nested": {"path": "offers"}, "mode": "median"})),
        from(json!({"nested": {"path": "offers"}, "nested_path": "offers"})),
        from(json!({"nested": {"path": "gone"}})),
        from(json!({"nested": {"filters": {}}})),
        from(json!({"nested_filter": {}})),
    ];
    assert_json_snapshot!(answers("nested-sort-distance", &searches).await);
}

#[tokio::test]
async fn with_the_rest_of_a_search() {
    let sort = json!([{"offers.price": {"nested": {"path": "offers", "filter": shop("x")}}}, "n"]);
    let stock = json!([{"offers.stock.count": {"nested": {"path": "offers.stock"}}}]);
    let every = json!({"match_all": {}});
    let inside = |query: &Value| json!({"nested": {"path": "offers", "query": query}});
    let mut shown = inside(&every);
    shown["nested"]["inner_hits"] = json!({"sort": stock});
    let searches = [
        json!({"sort": sort, "size": 2}),
        json!({"sort": sort, "search_after": [4.0, 2]}),
        json!({"sort": sort, "query": inside(&shop("y"))}),
        json!({"sort": sort, "query": {"range": {"n": {"gte": 3}}}, "post_filter": {"range": {"n": {"lte": 5}}}}),
        json!({"sort": ["n"], "query": shown}),
        json!({"size": 0, "aggs": {"best": {"top_hits": {"sort": sort}}}}),
    ];
    assert_json_snapshot!(answers("nested-sort-search", &searches).await);
}

#[tokio::test]
async fn refusals() {
    let price = |entry: Value| by("offers.price", &entry);
    let nested = |nested: Value| by("offers.price", &json!({"nested": nested}));
    let searches = [
        nested(json!({"path": "gone"})),
        nested(json!({"path": "n"})),
        by("box.x", &json!({"nested": {"path": "box"}})),
        nested(json!({"path": "offers", "nested": {"path": "offers.stock", "max_children": 1}})),
        price(json!({"mode": "median", "nested": {"path": "offers"}})),
        by(
            "offers.shop",
            &json!({"mode": "sum", "nested": {"path": "offers"}}),
        ),
        nested(json!("offers")),
        nested(json!([])),
        nested(json!({"path": "offers", "nested": "x"})),
        nested(json!({"path": null})),
        nested(json!({"path": "offers", "filters": {}})),
        nested(json!({"path": "offers", "max_children": "x"})),
        nested(json!({"path": "offers", "filter": {}})),
        nested(json!({"path": "offers", "filter": {"nope": {}}})),
        price(json!({"nested_path": 1})),
        price(json!({"nested_path": "offers", "nested_filter": "x"})),
        price(json!({"nested_path": "offers", "nested": {"path": "offers"}})),
        price(json!({"nested": {"path": "offers"}, "nested_filter": shop("x")})),
        by("_score", &json!({"nested": {"path": "offers"}})),
        by("offers.gone", &json!({"nested": {"path": "offers"}})),
    ];
    assert_json_snapshot!(answers("nested-sort-refused", &searches).await);
}
