//! Aggregations on `nested` objects for a user whose role hides documents and fields.

use serde_json::{Value, json};

use super::{admin, people};

/// Kirk may see three documents with four cars. Neither the sample nor the background has Spock's cars.
#[tokio::test]
async fn samples_and_backgrounds_have_no_hidden_objects() {
    let (fixture, (name, value)) = people().await;
    let mapping = json!({"properties": {"cars": {"type": "nested", "properties": {
        "maker": {"type": "keyword"}, "n": {"type": "long"},
    }}}});
    admin(&fixture.server, "PUT", "/people/_mapping", &mapping).await;
    for (id, owner, makers) in [
        ("4", "spock", vec!["lada", "lada", "saab"]),
        ("5", "kirk", vec!["saab", "fiat", "saab", "lada"]),
        ("6", "spock", vec!["saab"; 5]),
    ] {
        let cars = (1..).zip(makers);
        let cars: Vec<Value> = cars
            .map(|(n, maker)| json!({"maker": maker, "n": n}))
            .collect();
        let doc = json!({"owner": owner, "cars": cars});
        let path = format!("/people/_doc/{id}?refresh=true");
        admin(&fixture.server, "PUT", &path, &doc).await;
    }
    let makers = json!({"significant_terms": {"field": "cars.maker", "min_doc_count": 1}});
    let body = json!({"size": 0, "aggs": {"cars": {"nested": {"path": "cars"}, "aggs": {
        "late": {"filter": {"range": {"cars.n": {"gte": 2}}}, "aggs": {"makers": makers}},
        "best": {"sampler": {"shard_size": 3}, "aggs": {
            "n": {"sum": {"field": "cars.n"}}, "makers": {"terms": {"field": "cars.maker"}},
        }},
    }}}});

    let response = fixture
        .server
        .post("/people/_search")
        .add_header(name, value)
        .json(&body)
        .await;

    let cars = &response.json::<Value>()["aggregations"]["cars"];
    assert_eq!(cars["doc_count"], 4);
    let late = &cars["late"]["makers"];
    assert_eq!(
        (&late["doc_count"], &late["bg_count"]),
        (&json!(3), &json!(7))
    );
    let best = &cars["best"];
    assert_eq!(
        (&best["doc_count"], &best["n"]["value"]),
        (&json!(3), &json!(6.0))
    );
    let makers = json!([{"key": "saab", "doc_count": 2}, {"key": "fiat", "doc_count": 1}]);
    assert_eq!(best["makers"]["buckets"], makers);
}
