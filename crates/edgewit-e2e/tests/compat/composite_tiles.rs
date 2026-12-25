//! `geotile_grid` as a source of a `composite`: pages of the tiles of a map.
//! <https://docs.opensearch.org/3.10/aggregations/bucket/composite/>

use reqwest::StatusCode;
use serde_json::json;

use crate::{
    call::{call, ok},
    composite_missing::shown,
    index::{delete_index_quietly, put_index, unique_name},
};

/// Two places in Helsinki, one in New York, both, none, and the corners of the map.
const DOCUMENTS: [&str; 8] = [
    r#"{"p":[24.94,60.17],"k":"a","f":1}"#,
    r#"{"p":[24.95,60.17],"k":"b","f":2}"#,
    r#"{"p":[-73.9,40.7],"k":"a","f":3}"#,
    r#"{"p":[[24.94,60.17],[-73.9,40.7]],"k":"c","f":4}"#,
    r#"{"k":"d","f":5}"#,
    r#"{"p":[0,0],"f":6}"#,
    r#"{"p":[180,-89.9],"k":"z","f":7}"#,
    r#"{"p":[-180,89.9],"f":8}"#,
];

/// Bodies of `composite`, each with a sum inside its buckets.
const REQUESTS: &[&str] = &[
    // Precisions.
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":29}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":"3"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":"100km"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":30}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":-1}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":"x"}}}]}"#,
    // Orders, and places that are missing.
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"order":"desc"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"missing_bucket":true}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"missing_bucket":true,"missing_order":"last"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"missing_bucket":true,"order":"desc","missing_order":"first"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"nope","precision":3}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"nope","precision":3,"missing_bucket":true}}}]}"#,
    // Pages.
    r#"{"size":1,"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"size":1,"after":{"g":"3/2/3"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":"3/4/2"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"order":"desc"}}}]}"#,
    r#"{"after":{"g":"4/2/3"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":"3/99/99"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":5},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":null},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"missing_bucket":true}}}]}"#,
    r#"{"after":{"g":null},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":"x"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    r#"{"after":{"g":"3/2"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}}]}"#,
    // With other sources, and through an alias.
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}},{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"sources":[{"k":{"terms":{"field":"k","missing_bucket":true}}},{"g":{"geotile_grid":{"field":"p","precision":3,"missing_bucket":true}}}]}"#,
    r#"{"size":2,"after":{"g":"3/4/2","k":"a"},"sources":[{"g":{"geotile_grid":{"field":"p","precision":3}}},{"k":{"terms":{"field":"k"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"elsewhere","precision":3}}}]}"#,
    // A part of the map.
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","precision":3,"bounds":{"top_left":[0,90],"bottom_right":[30,0]}}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","bounds":5}}}]}"#,
    // What is refused.
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","format":"x"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","shard_size":3}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"p","size":3}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"f"}}}]}"#,
    r#"{"sources":[{"g":{"geotile_grid":{"field":"k"}}}]}"#,
    r#"{"sources":[{"g":{"geohash_grid":{"field":"p"}}}]}"#,
];

#[tokio::test]
async fn tiles_of_a_map_come_in_pages() {
    let index = unique_name("composite-tiles");
    let body = json!({
        "settings": {"number_of_shards": 1},
        "mappings": {"properties": {
            "p": {"type": "geo_point"}, "k": {"type": "keyword"}, "f": {"type": "double"},
            "elsewhere": {"type": "alias", "path": "p"},
        }},
    });
    assert_eq!(
        put_index(&index, Some(&body)).await.status(),
        StatusCode::OK
    );
    let bulk: String = DOCUMENTS
        .iter()
        .flat_map(|source| ["{\"index\":{}}\n", source, "\n"])
        .collect();
    let answer = ok("POST", &format!("/{index}/_bulk?refresh=true"), Some(&bulk)).await;
    assert_eq!(answer["errors"], false, "{answer}");

    let mut lines = Vec::new();
    for request in REQUESTS {
        let body = format!(
            r#"{{"size":0,"aggs":{{"c":{{"composite":{request},"aggs":{{"s":{{"sum":{{"field":"f"}}}}}}}}}}}}"#
        );
        let (status, answer) = call("POST", &format!("/{index}/_search"), Some(&body)).await;
        lines.push(format!("{request}\n  {}", shown(status, &answer)));
    }
    delete_index_quietly(&index).await;

    insta::assert_snapshot!(lines.join("\n"));
}
