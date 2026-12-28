use rstest::rstest;
use serde_json::{Value, json};

use super::{Fields, group, of};

/// The types of the index that OpenSearch was asked with.
fn type_of(field: &str) -> Option<String> {
    let kind = match field {
        "k" | "ne.k" | "t.raw" => "keyword",
        "t" => "text",
        "n" => "integer",
        "o.p" => "long",
        "d" => "date",
        "g" => "geo_point",
        "s" => "geo_shape",
        "v" => "knn_vector",
        _ => return None,
    };
    Some(kind.to_owned())
}

const ALL: Fields<'_> = Fields {
    has_names: true,
    type_of: Some(&type_of),
};

/// The names of the groups are those that OpenSearch 3.10.1 gave the same searches.
#[rstest]
#[case::nothing(json!({}), "00")]
#[case::term(json!({"query": {"term": {"k": "a"}}}), "83e92df8653802b2e24216d93aca7895")]
#[case::sub_field(json!({"query": {"term": {"t.raw": "a"}}}), "25615c680049e5326fc34b17844df346")]
#[case::unmapped(json!({"query": {"term": {"zz": "a"}}}), "2061f5755847a0d86eeff71af3916f3f")]
#[case::terms(json!({"query": {"terms": {"k": ["a"], "boost": 2}}}), "75f440f5fa36dd6e838fcf6017d5b205")]
#[case::exists(json!({"query": {"exists": {"field": "o.p"}}}), "12d2a55d3d5dd90de1280a6f9d0792fe")]
#[case::bool(json!({"query": {"bool": {"must": {"term": {"k": "a"}}, "filter": [{"range": {"n": {"gte": 1}}}, {"exists": {"field": "n"}}], "must_not": {"match": {"t": "a"}}, "should": [{"term": {"k": "a"}}, {"match_all": {}}]}}}), "6d3b90661f128880898a7be519d6b15c")]
#[case::bool_in_bool(json!({"query": {"bool": {"must": [{"bool": {"should": [{"term": {"k": "a"}}]}}, {"term": {"k": "a"}}]}}}), "30db9384b435a449877abc3668752b75")]
#[case::boosting(json!({"query": {"boosting": {"positive": {"term": {"k": "a"}}, "negative": {"bool": {"must": {"term": {"k": "a"}}}}, "negative_boost": 0.5}}}), "a61f1c875ea42f843fe9a5f96767c931")]
#[case::constant_score(json!({"query": {"constant_score": {"filter": {"bool": {"must": {"term": {"k": "a"}}}}}}}), "f567e814e6e49819d1c59faf3e5a21b4")]
#[case::dis_max(json!({"query": {"dis_max": {"queries": [{"term": {"k": "a"}}, {"bool": {"must": {"term": {"k": "a"}}}}]}}}), "935f9c187f9e43a7cecf8a39c9eb88c2")]
#[case::function_score(json!({"query": {"function_score": {"query": {"term": {"k": "a"}}, "functions": [{"filter": {"match": {"t": "a"}}, "weight": 2}]}}}), "9cad76d6a16e7ebcaba2f409b41493b3")]
#[case::functions_alone(json!({"query": {"function_score": {"functions": [{"weight": 2}]}}}), "10179debb7c0f4a46cd6f97385aaf6af")]
#[case::nested(json!({"query": {"nested": {"path": "ne", "query": {"term": {"ne.k": "a"}}}}}), "611bccaaa2deae7bb5f61185f8dc9af")]
#[case::geo_distance(json!({"query": {"geo_distance": {"distance": "1km", "g": [1, 2], "validation_method": "STRICT"}}}), "4010c0d61625ad1085b24e819d567c02")]
#[case::geo_shape(json!({"query": {"geo_shape": {"s": {"shape": {"type": "point", "coordinates": [1, 2]}, "relation": "intersects"}, "ignore_unmapped": true}}}), "da4bd8e339e15a8b32beb380ec772eec")]
#[case::span_near(json!({"query": {"span_near": {"clauses": [{"span_term": {"t": "a"}}, {"span_or": {"clauses": [{"span_term": {"t": "b"}}]}}], "slop": 1}}}), "f1038e8cd5dd07e9ab91a7f9d4dbe868")]
#[case::span_not(json!({"query": {"span_not": {"include": {"span_term": {"t": "b"}}, "exclude": {"span_term": {"t": "a"}}}}}), "b23992048487a325d66634dd3b5e8abd")]
#[case::span_multi(json!({"query": {"span_multi": {"match": {"prefix": {"t": "a"}}}}}), "2ddd207a1508f27278822b2d336dd58b")]
#[case::field_masking_span(json!({"query": {"field_masking_span": {"query": {"span_term": {"t": "a"}}, "field": "k"}}}), "e4a12a26f91dbfdd87abcbec82edc893")]
#[case::has_child(json!({"query": {"has_child": {"type": "c", "query": {"bool": {"must": {"term": {"k": "a"}}}}}}}), "f15cc35fd4bf101781e071e371690b96")]
#[case::percolate(json!({"query": {"percolate": {"field": "q", "document": {"k": "a"}}}}), "7d18a114fc8d1ee3995f809ea92a09cf")]
#[case::knn_with_filter(json!({"query": {"knn": {"v": {"vector": [1, 2], "k": 2, "filter": {"bool": {"must": {"term": {"k": "a"}}}}}}}}), "e9f19417dc7d8d672e8ef8eafa13f7d6")]
#[case::hybrid(json!({"query": {"hybrid": {"queries": [{"term": {"k": "a"}}, {"match": {"t": "a"}}]}}}), "6fece1e8f1f6ae2fc235f86efec724fb")]
#[case::span_or(json!({"query": {"span_or": {"clauses": [{"span_term": {"t": "a"}}, {"span_first": {"match": {"span_term": {"t": "b"}}, "end": 2}}]}}}), "83762036cfa6b5aa207a58a68521eed6")]
#[case::significant_text(json!({"aggs": {"a": {"significant_text": {"field": "t"}}}}), "57c4c628d0d98d2c7bc84eb7c25843ca")]
#[case::aggregations(json!({"size": 0, "aggs": {"b": {"terms": {"field": "k"}, "aggs": {"m": {"max": {"field": "n"}}, "a": {"avg": {"field": "n"}}, "d": {"min": {"field": "n"}}, "bs": {"bucket_sort": {"size": 1}}}}, "a": {"avg": {"field": "n"}}}}), "1552f4fccafeb88ee69dd2e1a51d24ce")]
#[case::aggregations_three_deep(json!({"aggs": {"b": {"terms": {"field": "k"}, "aggs": {"c": {"terms": {"field": "k"}, "aggs": {"x": {"sum": {"field": "n"}}}}, "y": {"histogram": {"field": "n", "interval": 1}, "aggs": {"z": {"sum": {"field": "n"}}, "q": {"cumulative_sum": {"buckets_path": "z"}}}}}}, "s": {"stats_bucket": {"buckets_path": "b._count"}}}}), "425324e0a876452c57a853e6cc37e423")]
#[case::aggregations_without_fields(json!({"aggs": {"f": {"filter": {"bool": {"must": {"term": {"k": "a"}}}}, "aggs": {"x": {"top_hits": {}}}}, "g": {"filters": {"filters": {"a": {"term": {"k": "a"}}}}}, "c": {"composite": {"sources": [{"k": {"terms": {"field": "k"}}}]}}, "gl": {"global": {}}, "ne": {"nested": {"path": "ne"}, "aggs": {"r": {"reverse_nested": {}}}}}}), "31387508b1e7ffdd9d194eb5433b92de")]
#[case::aggregations_by_their_long_name(json!({"aggregations": {"b": {"terms": {"field": "k"}, "aggregations": {"m": {"max": {"field": "n"}}}, "meta": {"a": 1}}}}), "25e230e8a1f41736413f4f7e55de179b")]
#[case::sort(json!({"sort": [{"n": "desc"}, {"k": {"order": "asc"}}, "_score", "d", "_doc"]}), "764867b492a14e6a90cd423a07abee7")]
#[case::sort_by_distance(json!({"sort": [{"_geo_distance": {"g": [1, 2], "order": "desc"}}, {"_geo_distance": {"g": [1, 2]}}]}), "847c109f74be76db8fecb1228efca73e")]
#[case::all_three(json!({"query": {"term": {"k": "a"}}, "aggs": {"a": {"avg": {"field": "n"}}}, "sort": ["n"]}), "498b2eb6810f2aac0e494cf2fad7c4b")]
fn a_group_has_the_name_that_opensearch_gives_it(#[case] source: Value, #[case] expected: &str) {
    assert_eq!(group(&of(&source, ALL)), expected);
}

#[test]
fn a_shape_is_a_tree_of_names_without_values() {
    let source = json!({
        "query": {"bool": {
            "must_not": {"exists": {"field": "zz"}},
            "must": [{"term": {"k": {"value": "a", "boost": 2}}}, {"match_all": {}}],
        }},
        "aggs": {
            "z": {"max_bucket": {"buckets_path": "a>b"}},
            "y": {"terms": {"field": "k"}, "aggs": {"b": {"sum": {"field": "n"}}}},
            "x": {"filter": {"match_all": {}}, "meta": {"by": "me"}},
        },
        "sort": ["_score", {"n": {"order": "DESC"}}],
    });
    let expected = "\
bool []
  must:
    term [k, keyword]
    match_all []
  must_not:
    exists [zz]
aggregation:
  filter []
  terms [k, keyword]
    aggregation:
      sum [n, integer]
  pipeline aggregation:
    max_bucket
sort:
  desc []
  desc [n, integer]
";
    assert_eq!(of(&source, ALL), expected);
}

#[rstest]
#[case::names(Fields { has_names: true, type_of: None }, "term [k]\n")]
#[case::types(Fields { has_names: false, type_of: Some(&type_of) }, "term [keyword]\n")]
#[case::neither(Fields { has_names: false, type_of: None }, "term\n")]
fn a_shape_shows_what_it_should_of_a_field(#[case] fields: Fields<'_>, #[case] expected: &str) {
    assert_eq!(of(&json!({"query": {"term": {"k": 1}}}), fields), expected);
}

const NONE: &str = "match_none []\n";

#[rstest]
#[case::empty_bool(json!({"bool": {"must": []}}), "match_all []\n")]
#[case::wrapped(json!({"wrapper": {"query": "eyJ0ZXJtIjp7ImsiOiJhIn19"}}), "term [k, keyword]\n")]
#[case::must(json!({"bool": {"must": {"match_none": {}}, "should": {"match_all": {}}}}), NONE)]
#[case::filter(json!({"bool": {"filter": [{"match_all": {}}, {"match_none": {}}]}}), NONE)]
#[case::only_should(json!({"bool": {"should": {"match_none": {}}, "must_not": {"match_all": {}}}}), NONE)]
#[case::constant(json!({"constant_score": {"filter": {"match_none": {}}}}), NONE)]
#[case::function(json!({"function_score": {"query": {"match_none": {}}}}), NONE)]
#[case::one_of_two(
    json!({"bool": {"should": [{"match_none": {}}, {"match_all": {}}]}}),
    "bool []\n  should:\n    match_none []\n    match_all []\n"
)]
#[case::beside_a_must(
    json!({"bool": {"should": {"match_none": {}}, "must": {"match_all": {}}}}),
    "bool []\n  must:\n    match_all []\n  should:\n    match_none []\n"
)]
#[case::beside_a_filter(
    json!({"bool": {"should": {"match_none": {}}, "filter": {"match_all": {}}}}),
    "bool []\n  filter:\n    match_all []\n  should:\n    match_none []\n"
)]
fn a_query_that_finds_all_or_nothing_is_only_that(#[case] query: Value, #[case] expected: &str) {
    assert_eq!(of(&json!({ "query": query }), ALL), expected);
}

#[rstest]
#[case::within("span_within")]
#[case::containing("span_containing")]
fn opensearch_has_no_shape_for(#[case] name: &str) {
    let span = |text: &str| json!({"span_term": {"t": text}});
    let query = json!({name: {"little": span("a"), "big": span("b")}});
    let term = "    span_term [t, text]\n";
    let expected = format!("{name} []\n  must:\n{term}  must:\n{term}");
    assert_eq!(of(&json!({ "query": query }), ALL), expected);
}
