//! `typed_keys` of `_search`, `_msearch` and scrolls: the type of each aggregation and suggestion in front of its name, as
//! OpenSearch 3.10.1 writes them. Its Java client reads an answer with them.
//! <https://docs.opensearch.org/3.10/api-reference/search-apis/search/>

use reqwest::StatusCode;
use rstest::rstest;
use serde_json::{Map, Value, json};

use crate::{
    call::ok,
    index::{delete_index_quietly, put_index, unique_name},
};

async fn drinks() -> String {
    let name = unique_name("typed-keys");
    let body = json!({
        "settings": {"number_of_shards": 1, "number_of_replicas": 0},
        "mappings": {"properties": {
            "k": {"type": "keyword"},
            "l": {"type": "long"},
            "u": {"type": "unsigned_long"},
            "d": {"type": "double"},
            "at": {"type": "date"},
            "t": {"type": "text"},
            "s": {"type": "completion"},
            "o": {"type": "nested", "properties": {"k": {"type": "keyword"}}},
        }},
    });
    assert_eq!(put_index(&name, Some(&body)).await.status(), StatusCode::OK);
    let lines = (0..4).fold(String::new(), |lines, n| {
        let doc = json!({
            "k": format!("k{}", n % 2), "l": n, "u": n, "d": f64::from(n) / 2.0, "at": 86_400_000 * i64::from(n),
            "t": "coffee cup", "s": "coffee", "o": [{"k": "x"}],
        });
        format!("{lines}{{\"index\":{{}}}}\n{doc}\n")
    });
    let path = format!("/{name}/_bulk?refresh=true");
    assert_eq!(ok("POST", &path, Some(&lines)).await["errors"], false);
    name
}

/// The names in `results` that have a type, those inside a bucket after the bucket's own.
fn names(results: &Value) -> Vec<String> {
    fn add(value: &Value, above: &str, found: &mut Vec<String>) {
        match value {
            Value::Object(object) => {
                for (name, value) in object {
                    let mut above = above.to_owned();
                    if name.contains('#') {
                        above = format!("{above}{name}");
                        found.push(above.clone());
                        above.push('>');
                    }
                    add(value, &above, found);
                }
            }
            Value::Array(items) => items.iter().for_each(|item| add(item, above, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    add(results, "", &mut found);
    found.sort();
    found.dedup();
    found
}

#[rstest]
#[case::text(json!({"terms": {"field": "k"}}), "sterms#a")]
#[case::whole_numbers(json!({"terms": {"field": "l"}}), "lterms#a")]
#[case::unsigned(json!({"terms": {"field": "u"}}), "ulterms#a")]
#[case::fractions(json!({"terms": {"field": "d"}}), "dterms#a")]
#[case::dates(json!({"terms": {"field": "at"}}), "lterms#a")]
#[case::unmapped(json!({"terms": {"field": "none"}}), "sterms#a")]
#[case::rare(json!({"rare_terms": {"field": "k"}}), "srareterms#a")]
#[case::rare_unmapped(json!({"rare_terms": {"field": "none"}}), "sterms#a")]
#[case::rare_numbers(json!({"rare_terms": {"field": "l"}}), "lrareterms#a")]
#[case::significant(json!({"significant_terms": {"field": "k", "min_doc_count": 1}}), "sigsterms#a")]
#[case::significant_numbers(json!({"significant_terms": {"field": "l", "min_doc_count": 1}}), "siglterms#a")]
#[case::percentiles(json!({"percentiles": {"field": "l"}}), "tdigest_percentiles#a")]
#[case::ranks(json!({"percentile_ranks": {"field": "l", "values": [1]}}), "tdigest_percentile_ranks#a")]
#[case::median(json!({"median_absolute_deviation": {"field": "l"}}), "median_absolute_deviation#a")]
#[case::cardinality(json!({"cardinality": {"field": "k"}}), "cardinality#a")]
#[case::stats(json!({"extended_stats": {"field": "l"}}), "extended_stats#a")]
#[case::weighted(json!({"weighted_avg": {"value": {"field": "l"}, "weight": {"field": "d"}}}), "weighted_avg#a")]
#[case::top_hits(json!({"top_hits": {"size": 1}}), "top_hits#a")]
#[case::missing(json!({"missing": {"field": "none"}}), "missing#a")]
#[case::ranges(json!({"range": {"field": "l", "ranges": [{"to": 2}]}}), "range#a")]
#[case::date_ranges(json!({"date_range": {"field": "at", "ranges": [{"to": "now"}]}}), "date_range#a")]
#[case::auto_dates(json!({"auto_date_histogram": {"field": "at", "buckets": 2}}), "auto_date_histogram#a")]
#[tokio::test]
async fn an_aggregation_has_its_type_in_its_name(#[case] agg: Value, #[case] name: &str) {
    let index = drinks().await;
    let body = json!({"aggs": {"a": agg}}).to_string();
    let path = format!("/{index}/_search?size=0&typed_keys=true");
    let answer = ok("POST", &path, Some(&body)).await;
    assert_eq!(names(&answer["aggregations"]), [name]);
    delete_index_quietly(&index).await;
}

#[rstest]
#[case::terms(json!({"terms": {"field": "k"}}), "sterms#a")]
#[case::filters(json!({"filters": {"filters": {"x": {"match_all": {}}}}}), "filters#a")]
#[case::global(json!({"global": {}}), "global#a")]
#[case::sampler(json!({"sampler": {}}), "sampler#a")]
#[case::diversified(json!({"diversified_sampler": {"field": "k"}}), "sampler#a")]
#[case::composite(json!({"composite": {"sources": [{"k": {"terms": {"field": "k"}}}, {"l": {"terms": {"field": "l"}}}]}}), "composite#a")]
#[case::several(json!({"multi_terms": {"terms": [{"field": "k"}, {"field": "l"}]}}), "multi_terms#a")]
#[tokio::test]
async fn an_aggregation_in_a_bucket_too(#[case] mut agg: Value, #[case] name: &str) {
    let index = drinks().await;
    agg["aggs"] = json!({"m": {"max": {"field": "l"}}, "s": {"stats": {"field": "l"}}});
    let body = json!({"aggs": {"a": agg}}).to_string();
    let path = format!("/{index}/_search?size=0&typed_keys");
    let answer = ok("POST", &path, Some(&body)).await;
    assert_eq!(
        names(&answer["aggregations"]),
        [
            name.to_owned(),
            format!("{name}>max#m"),
            format!("{name}>stats#s")
        ]
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn results_of_other_results_and_of_objects_too() {
    let index = drinks().await;
    let siblings = [
        "avg_bucket",
        "extended_stats_bucket",
        "max_bucket",
        "min_bucket",
        "percentiles_bucket",
        "stats_bucket",
        "sum_bucket",
    ];
    let mut aggs = Map::new();
    for kind in siblings {
        aggs.insert(kind.to_owned(), json!({kind: {"buckets_path": "h>m"}}));
    }
    aggs.insert(
        "h".to_owned(),
        json!({"histogram": {"field": "l", "interval": 2}, "aggs": {
            "m": {"max": {"field": "l"}},
            "d": {"derivative": {"buckets_path": "m"}},
            "c": {"cumulative_sum": {"buckets_path": "m"}},
        }}),
    );
    aggs.insert(
        "o".to_owned(),
        json!({"nested": {"path": "o"}, "aggs": {
            "back": {"reverse_nested": {}, "aggs": {"l": {"terms": {"field": "l"}}}},
        }}),
    );
    let path = format!("/{index}/_search?size=0&typed_keys=true");
    let answer = ok("POST", &path, Some(&json!({ "aggs": aggs }).to_string())).await;
    assert_eq!(
        names(&answer["aggregations"]),
        [
            "bucket_metric_value#max_bucket",
            "bucket_metric_value#min_bucket",
            "extended_stats_bucket#extended_stats_bucket",
            "histogram#h",
            "histogram#h>derivative#d",
            "histogram#h>max#m",
            "histogram#h>simple_value#c",
            "nested#o",
            "nested#o>reverse_nested#back",
            "nested#o>reverse_nested#back>lterms#l",
            "percentiles_bucket#percentiles_bucket",
            "simple_value#avg_bucket",
            "simple_value#sum_bucket",
            "stats_bucket#stats_bucket",
        ]
    );
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn suggestions_too() {
    let index = drinks().await;
    let body = json!({"suggest": {
        "a": {"text": "cofee", "term": {"field": "t"}},
        "b": {"text": "cofee", "phrase": {"field": "t"}},
        "c": {"prefix": "cof", "completion": {"field": "s"}},
    }})
    .to_string();
    for (query, expected) in [
        ("typed_keys", &["completion#c", "phrase#b", "term#a"][..]),
        ("typed_keys=false", &[]),
    ] {
        let answer = ok("POST", &format!("/{index}/_search?{query}"), Some(&body)).await;
        assert_eq!(names(&answer["suggest"]), expected, "{query}");
    }
    delete_index_quietly(&index).await;
}

#[tokio::test]
async fn each_search_of_a_msearch_and_a_scroll_has_them() {
    let index = drinks().await;
    let body = json!({"size": 1, "aggs": {"a": {"terms": {"field": "k"}}}});
    let lines = format!("{{}}\n{body}\n{{}}\n{body}\n");
    let path = format!("/{index}/_msearch?typed_keys=true");
    let answer = ok("POST", &path, Some(&lines)).await;
    for response in answer["responses"].as_array().unwrap() {
        assert_eq!(names(&response["aggregations"]), ["sterms#a"]);
    }

    let path = format!("/{index}/_search?scroll=1m&typed_keys=true");
    let page = ok("POST", &path, Some(&body.to_string())).await;
    assert_eq!(names(&page["aggregations"]), ["sterms#a"]);
    let opened = json!({"scroll_id": page["_scroll_id"]}).to_string();
    ok("DELETE", "/_search/scroll", Some(&opened)).await;
    delete_index_quietly(&index).await;
}
