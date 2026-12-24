//! How far into a value highlighting looks: `max_analyzer_offset`, and `index.highlight.max_analyzed_offset` (ADR 0232).
//! <https://docs.opensearch.org/3.10/search-plugins/searching-data/highlight/>

use insta::assert_json_snapshot;
use serde_json::{Value, json};

use crate::transcript::Transcript;

const PATH: &str =
    "/{index}/_search?filter_path=hits.hits._id,hits.hits.highlight,error.root_cause";

/// One segment, so that OpenSearch's errors name one document.
async fn texts(name: &str) -> Transcript {
    let mut t = Transcript::create(
        name,
        &json!({"mappings": {"properties": {
            "t": {"type": "text"},
            "k": {"type": "keyword"},
            "offsets": {"type": "text", "index_options": "offsets"},
            "vectors": {"type": "text", "term_vector": "with_positions_offsets"},
        }}}),
    )
    .await;
    let long = "two four five six seven eight";
    let document = json!({"t": [long, "bb two"], "k": "two", "offsets": long, "vectors": long});
    t.setup("PUT", "/{index}/_doc/1?refresh=true", &document.to_string())
        .await;
    t
}

fn search(highlight: &Value) -> String {
    json!({
        "query": {"multi_match": {"query": "two eight", "fields": ["t", "k", "offsets", "vectors"]}},
        "highlight": highlight,
    })
    .to_string()
}

#[tokio::test]
async fn words_up_to_a_place_are_marked() {
    let mut t = texts("highlight-place").await;
    let every = json!({"t": {}, "k": {}, "offsets": {}, "vectors": {}});
    for last in [
        json!(2),
        json!(3),
        json!(23),
        json!(24),
        json!("3"),
        json!(2.9),
        json!(0),
        json!(-1),
        json!("x"),
        json!(true),
        json!(null),
    ] {
        let whole = json!({"max_analyzer_offset": last, "fields": every});
        t.send("POST", PATH, Some(&search(&whole))).await;
        let one = json!({"fields": {"t": {"max_analyzer_offset": last}}});
        t.send("POST", PATH, Some(&search(&one))).await;
    }
    assert_json_snapshot!(t.finish().await);
}

/// The index says how long a value may be. A field with places in the index, and a search that says how far to look,
/// may be longer.
#[tokio::test]
async fn an_index_limits_the_length() {
    let mut t = texts("highlight-length").await;
    let limit = |longest: u32| json!({"index.highlight.max_analyzed_offset": longest}).to_string();
    let settings = "/{index}/_settings";
    for longest in [2, 35, 36] {
        t.setup("PUT", settings, &limit(longest)).await;
        for field in ["t", "k", "offsets", "vectors"] {
            for options in [json!({}), json!({"max_analyzer_offset": 3})] {
                let highlight = json!({"fields": {field: options}});
                t.send("POST", PATH, Some(&search(&highlight))).await;
            }
        }
    }
    assert_json_snapshot!(t.finish().await);
}
