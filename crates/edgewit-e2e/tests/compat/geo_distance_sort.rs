//! `_geo_distance` in `sort` (ADR 0230).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/sort/#sorting-by-geo-distance>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

/// Seven documents, numbered in `n`: some with one place in `p`, some with several, one without.
async fn places(name: &str) -> Transcript {
    let mut t = Transcript::create(
        name,
        &json!({"mappings": {"properties": {
            "n": {"type": "long"},
            "p": {"type": "geo_point"},
            "o": {"properties": {"x": {"type": "long"}}},
        }}}),
    )
    .await;
    let places = [
        json!({"p": "60.17,24.94"}),
        json!({"p": "59.33,18.07"}),
        json!({"p": ["52.52,13.4", "48.85,2.35"]}),
        json!({}),
        json!({"p": "-33.86,151.2"}),
        json!({"p": ["0,0", "60.17,24.94", "10,10"]}),
        json!({"p": "90,0"}),
    ];
    for (n, mut document) in (1..).zip(places) {
        document["n"] = json!(n);
        let path = format!("/{{index}}/_doc/{n}?refresh=true");
        t.setup("PUT", &path, &document.to_string()).await;
    }
    t
}

/// What each search answers.
async fn sorted(name: &str, searches: &[Value]) -> Value {
    let mut t = places(name).await;
    let path = "/{index}/_search?filter_path=hits.hits._id,hits.hits._score,hits.hits.sort,error.root_cause.type,error.root_cause.reason";
    for search in searches {
        t.send("POST", path, Some(&search.to_string())).await;
    }
    t.finish().await
}

/// A search sorted by the distance from Helsinki, with `given` in the entry.
fn from_helsinki(given: &Value) -> Value {
    let mut entry = json!({"p": {"lat": 60.17, "lon": 24.94}});
    for (name, value) in given.as_object().unwrap() {
        entry[name] = value.clone();
    }
    json!({"sort": [{"_geo_distance": entry}, "n"]})
}

#[tokio::test]
async fn orders_units_and_modes() {
    let searches = [
        json!({}),
        json!({"order": "desc", "unit": "km"}),
        json!({"mode": "max", "unit": "miles"}),
        json!({"mode": "avg", "unit": "km"}),
        json!({"mode": "median", "unit": "km"}),
        json!({"mode": "min", "order": "desc", "unit": "km"}),
        json!({"distance_type": "plane", "order": "desc"}),
        json!({"ignore_unmapped": true, "validation_method": "STRICT"}),
    ]
    .map(|given| from_helsinki(&given));
    assert_json_snapshot!(sorted("distance-sort", &searches).await);
}

#[tokio::test]
async fn places_to_measure_from() {
    let searches = [
        json!("60.17,24.94"),
        json!("ud9wr"),
        json!([24.94, 60.17]),
        json!([24.94, 60.17, 0, 0]),
        json!([[24.94, 60.17], [0, 0]]),
        json!(["60.17,24.94", {"lat": 0, "lon": 0}]),
        json!("POINT (24.94 60.17)"),
    ]
    .map(|from| {
        let entry = json!({"p": from, "unit": "km"});
        json!({"sort": [{"_geo_distance": entry}, "n"], "size": 5})
    });
    assert_json_snapshot!(sorted("distance-from", &searches).await);
}

#[tokio::test]
async fn with_the_rest_of_a_search() {
    let with = |given: Value| {
        let mut search = from_helsinki(&json!({"unit": "km"}));
        for (name, value) in given.as_object().unwrap() {
            search[name] = value.clone();
        }
        search
    };
    let searches = [
        with(json!({"size": 2})),
        with(json!({"search_after": [2000.0, 3]})),
        with(json!({"search_after": ["Infinity", 0]})),
        with(json!({"query": {"range": {"n": {"lt": 3}}}, "track_scores": true})),
        json!({"sort": {"_geo_distance": {"x": "1,2", "ignore_unmapped": true}}, "size": 2}),
        json!({"sort": [{"_geo_distance": {"p": {"lat": 91, "lon": 181}, "validation_method": "coerce"}}], "size": 2}),
    ];
    assert_json_snapshot!(sorted("distance-search", &searches).await);
}

#[tokio::test]
async fn refusals() {
    let mut searches: Vec<Value> = [
        json!({"mode": "sum"}),
        json!({"mode": "x"}),
        json!({"order": "x"}),
        json!({"unit": "parsec"}),
        json!({"distance_type": "x"}),
        json!({"validation_method": "x"}),
        json!({"ignore_unmapped": "x"}),
    ]
    .map(|given| from_helsinki(&given))
    .to_vec();
    searches.extend(
        [
            json!({}),
            json!({"unit": "km"}),
            json!({"p": []}),
            json!({"p": [1]}),
            json!({"p": [[1, 2, 3]]}),
            json!({"p": {"lat": 91, "lon": 0}}),
            json!({"p": {"lat": 0, "lon": 181}}),
            json!({"p": "1,2", "q": "3,4"}),
            json!({"x": "1,2"}),
            json!({"o": "1,2"}),
        ]
        .map(|entry| json!({"sort": [{"_geo_distance": entry}]})),
    );
    assert_json_snapshot!(sorted("distance-refused", &searches).await);
}
