use super::*;
use edgewit_core::{json_tree, search::request};

fn asked(options: &Value) -> SearchRequest {
    let node = json_tree::parse(&options.to_string()).unwrap();
    request::search(Some(&node), None, Some(3)).unwrap()
}

fn good() -> Bucket<Value> {
    Bucket::default()
        .enter("r")
        .with(json!({"match": {"r.w": "good"}}))
}

#[test]
fn the_objects_of_a_document_take_the_options() {
    let options = json!({
        "from": 2, "size": 5, "sort": ["_score", {"r.s": "desc"}], "_source": ["r.a"],
        "version": true, "explain": true, "track_scores": true, "seq_no_primary_term": true,
    });
    let hits = shown(&json!({}), &good(), &asked(&options), &options);
    assert_eq!(
        hits,
        json!({
            "name": "_top_hits", "_unlimited": true, "size": 7,
            "sort": [{"r.s": "desc"}], "_source": ["r.a"],
        })
    );
}

/// What the search looks for is marked, not what makes the bucket.
#[test]
fn words_of_the_query_are_marked() {
    let options = json!({"highlight": {"fields": {"r.w": {}}}});
    let marks = |query: &Value| {
        let hits = shown(
            &json!({ "query": query }),
            &good(),
            &asked(&options),
            &options,
        );
        hits["highlight"]["highlight_query"].clone()
    };
    let fast = json!({"match": {"r.w": "fast"}});
    let nested = |path: &str, query: &Value| json!({"nested": {"path": path, "query": query}});
    let query = json!({"bool": {
        "must": [nested("r", &fast), nested("o", &fast)], "must_not": [nested("r", &fast)],
    }});
    assert_eq!(marks(&query), json!({"bool": {"should": [fast]}}));
    assert_eq!(marks(&fast), json!({"match_none": {}}));
}

#[test]
fn documents_sort_by_their_best_object() {
    let scope = good().enter("r.v");
    let level = json!({
        "path": "r", "filter": {"match": {"r.w": "good"}},
        "nested": {"path": "r.v", "filter": {"match_all": {}}},
    });
    let sort =
        json!([{"r.v.z": "desc"}, "_score", {"r.v.b": {"order": "asc", "nested_path": "r.v"}}]);
    assert_eq!(
        by_objects(&sort, scope.levels()),
        [
            json!({"r.v.z": {"order": "desc", "nested": level}}),
            json!({"_score": "desc"}),
            json!({"r.v.b": {"order": "asc", "nested": {
                "path": "r", "filter": {"match": {"r.w": "good"}},
                "nested": {
                    "path": "r.v", "filter": {"match_all": {}},
                    "nested": {"path": "r.v", "filter": {"match_none": {}}},
                },
            }}}),
            json!({"_doc": "asc"}),
        ]
    );
}

#[test]
fn a_sort_by_what_is_inside_goes_on() {
    let sort =
        json!({"r.v.z": {"nested_path": "r.v", "nested_filter": {"exists": {"field": "r.v.b"}}}});
    let inside = json!({"path": "r.v", "filter": {"exists": {"field": "r.v.b"}}});
    let level = json!({"path": "r", "filter": {"match": {"r.w": "good"}}, "nested": inside});
    assert_eq!(
        by_objects(&sort, good().levels())[0],
        json!({"r.v.z": {"nested": level}})
    );
}
