//! `distance_feature` as OpenSearch 3.10.1 answers it (ADR 0251).
//! <https://docs.opensearch.org/3.10/query-dsl/specialized/distance-feature/>

use std::fmt::Write;

use insta::assert_json_snapshot;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
    intervals::found,
};

/// Seven documents with dates and places in one shard.
async fn documents() -> String {
    let name = unique_name("distance-feature");
    let date = |more: Value| {
        let mut field = json!({"type": "date"});
        for (param, value) in more.as_object().unwrap() {
            field[param] = value.clone();
        }
        field
    };
    let mappings = json!({"properties": {
        "d": date(json!({})), "nanos": {"type": "date_nanos"}, "g": {"type": "geo_point"},
        "unindexed": date(json!({"index": false})), "no_values": date(json!({"doc_values": false})),
        "slashes": date(json!({"format": "yyyy/MM/dd"})), "al": {"type": "alias", "path": "d"},
        "n": {"type": "long"}, "range": {"type": "date_range"}, "o": {"properties": {"d": date(json!({}))}},
        "place": {"type": "geo_point", "index": false}, "no_places": {"type": "geo_point", "doc_values": false},
    }});
    let index = json!({"settings": {"number_of_shards": 1}, "mappings": mappings});
    put_index(&name, Some(&index)).await;
    let dates = [
        json!("2024-01-01"),
        json!("2024-01-02T12:00:00Z"),
        json!("2024-01-10"),
        json!(null),
        json!(["2023-12-01", "2024-01-03"]),
        json!("1969-07-20T20:17:40.123Z"),
        json!("0800-12-25"),
    ];
    let places = [
        json!("10,10"),
        json!({"lat": 10, "lon": 10.5}),
        json!("11,11"),
        json!(null),
        json!(["0,0", "10,10.1"]),
        json!("-10,-170"),
        json!("90,0"),
    ];
    let mut lines = String::new();
    for (id, (date, place)) in dates.into_iter().zip(places).enumerate() {
        let line = json!({"index": {"_id": id.to_string()}});
        let mut document = json!({
            "d": date, "unindexed": date, "no_values": date, "o": {"d": date}, "n": id, "g": place, "place": place,
            "no_places": place, "slashes": format!("2024/01/0{}", id + 1),
        });
        if id < 6 {
            document["nanos"] = date;
        }
        writeln!(lines, "{line}\n{document}").unwrap();
    }
    ok("POST", &format!("/{name}/_bulk?refresh=true"), Some(&lines)).await;
    name
}

/// What each of `queries` finds, by the parameters.
async fn compared(queries: impl IntoIterator<Item = Value>) -> Map<String, Value> {
    let name = documents().await;
    let mut all = Map::new();
    for query in queries {
        let shown = query.to_string().replace('"', "");
        let answer = found(&name, &json!({"distance_feature": query})).await;
        all.insert(shown, answer);
    }
    delete_index_quietly(&name).await;
    all
}

/// The distance of `d` from the start of 2024, or of `g` from a place, with the parameters of `more` in their place.
fn near(field: &str, more: &Value) -> Value {
    let mut all = match field {
        "g" => json!({"field": "g", "origin": "10,10", "pivot": "10km"}),
        _ => json!({"field": field, "origin": "2024-01-01", "pivot": "1d"}),
    };
    for (name, value) in more.as_object().unwrap() {
        all[name] = value.clone();
    }
    all
}

#[tokio::test]
async fn fields() {
    let fields = [
        "d",
        "nanos",
        "g",
        "unindexed",
        "no_values",
        "slashes",
        "al",
        "n",
        "range",
        "o.d",
        "o",
        "none",
        "_id",
        "",
    ];
    let mut queries: Vec<Value> = fields.map(|field| near(field, &json!({}))).to_vec();
    queries.push(near("slashes", &json!({"origin": "2024/01/02"})));
    for field in ["place", "no_places", "none"] {
        queries.push(near("g", &json!({ "field": field })));
    }
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn origins() {
    let dates = [
        json!("2024-01-02||/M"),
        json!("2024-01-02||+1d"),
        json!("2024-01"),
        json!("2024"),
        json!(1_704_067_200_000_i64),
        json!("1704067200000"),
        json!(1.5),
        json!(-1),
        json!("x"),
        json!(null),
        json!(true),
        json!([1, 2]),
        json!({"lat": 1, "lon": 2}),
    ];
    let places = [
        json!([10, 10]),
        json!({"lat": 10, "lon": 10}),
        json!("s1z0gs3y0zh7"),
        json!("POINT (10 10)"),
        json!("90,0"),
        json!("0,180"),
        json!("0,-180"),
        json!("90.1,10"),
        json!("10,190"),
        json!("a,b"),
        json!(5),
        json!({"lat": 1}),
        json!(["a", 1]),
        json!(true),
    ];
    let mut queries = Vec::new();
    for (field, origins) in [("d", &dates[..]), ("g", &places[..])] {
        for origin in origins {
            queries.push(near(field, &json!({ "origin": origin })));
        }
    }
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn pivots() {
    let times = [
        json!("12h"),
        json!("1ms"),
        json!("100micros"),
        json!("1D"),
        json!(" 1 d "),
        json!("1000000d"),
        json!("0"),
        json!("0d"),
        json!("-1"),
        json!("-1d"),
        json!("-2d"),
        json!("1"),
        json!("1M"),
        json!("1w"),
        json!("1.5h"),
        json!("x"),
        json!(1),
    ];
    let nanos = [
        json!("1nanos"),
        json!("500micros"),
        json!("90000d"),
        json!("-1"),
    ];
    let lengths = [
        json!("1m"),
        json!("1"),
        json!("1.5km"),
        json!("1e3m"),
        json!("1 km"),
        json!("1mi"),
        json!("1d"),
        json!("0km"),
        json!("-1km"),
        json!("x"),
        json!(5),
    ];
    let mut queries = Vec::new();
    for (field, pivots) in [
        ("d", &times[..]),
        ("nanos", &nanos[..]),
        ("g", &lengths[..]),
    ] {
        for pivot in pivots {
            queries.push(near(field, &json!({ "pivot": pivot })));
        }
    }
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn parameters() {
    let queries = [
        near("d", &json!({"boost": 2.5})),
        near("d", &json!({"boost": "2"})),
        near("d", &json!({"boost": 0})),
        near("d", &json!({"boost": "x"})),
        near("d", &json!({"boost": []})),
        near("d", &json!({"boost": 1e38, "pivot": "1000d"})),
        near("d", &json!({"_name": "z"})),
        near("d", &json!({"_name": 1})),
        near("d", &json!({"foo": 1})),
        near("d", &json!({"field": 1})),
        json!({"field": "d", "origin": "now"}),
        json!({"field": "d", "pivot": "1d"}),
        json!({"origin": "now"}),
        json!({}),
        json!([]),
        json!("x"),
    ];
    assert_json_snapshot!(compared(queries).await);
}

#[tokio::test]
async fn beside_other_queries() {
    let name = documents().await;
    let near = json!({"distance_feature": near("d", &json!({}))});
    let mut all = Map::new();
    for (what, query) in [
        (
            "should",
            json!({"bool": {"must": {"match_all": {}}, "should": near}}),
        ),
        (
            "must",
            json!({"bool": {"must": [near, {"range": {"n": {"lte": 2}}}]}}),
        ),
        ("filter", json!({"bool": {"filter": near}})),
        ("must_not", json!({"bool": {"must_not": near}})),
        (
            "constant_score",
            json!({"constant_score": {"filter": near}}),
        ),
        (
            "dis_max",
            json!({"dis_max": {"queries": [near, {"term": {"n": 2}}]}}),
        ),
    ] {
        all.insert(what.to_owned(), found(&name, &query).await);
    }
    delete_index_quietly(&name).await;
    assert_json_snapshot!(all);
}
