//! Queries as OpenSearch 3.10.1's `_validate/query?explain=true` showed them.

use rstest::rstest;
use serde_json::{Value, json};

use super::describe;
use crate::{json_tree, mapping::Mappings, search::query};

fn shown(body: &Value) -> String {
    let mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text"},
        "y": {"type": "search_as_you_type"},
        "m": {"type": "match_only_text"},
        "k": {"type": "keyword"},
        "n": {"type": "long"},
        "low": {"type": "keyword", "normalizer": "lowercase"},
        "plain": {"type": "keyword", "doc_values": false},
    }}))
    .expect("mappings");
    let node = json_tree::parse(&body.to_string()).expect("json");
    describe(&query::parse(&node).expect("query"), &mappings)
}

#[rstest]
#[case(json!({"match_all": {}}), "ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*))")]
#[case(json!({"match_all": {"boost": 2}}),
    "(ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*)))^2.0")]
#[case(json!({"term": {"k": "a"}}), "ConstantScore(k:a)")]
#[case(json!({"term": {"t": "Quick"}}), "t:Quick")]
#[case(json!({"term": {"m": "Quick"}}), "ConstantScore(m:Quick)")]
#[case(json!({"match": {"m": "quick fox"}}), "ConstantScore(m:quick) ConstantScore(m:fox)")]
#[case(json!({"match_phrase": {"m": "quick fox"}}), 
    "SourceFieldMatchQuery (delegate query: [ #m:quick #m:fox ], filter query: [ m:\"quick fox\"])")]
#[case(json!({"match_phrase": {"y": "quick fox"}}), "y._2gram:\"quick fox\"")]
#[case(json!({"match_phrase": {"y": "a quick red fox"}}), "y._3gram:\"a quick red quick red fox\"")]
#[case(json!({"prefix": {"y": "quick f"}}), "ConstantScore(y._index_prefix:quick f)")]
#[case(json!({"term": {"n": 5}}), "IndexOrDocValuesQuery(indexQuery=n:[5 TO 5], dvQuery=n:[5 TO 5])")]
#[case(json!({"term": {"k": {"value": "a", "boost": 2}}}), "(ConstantScore(k:a))^2.0")]
#[case(json!({"terms": {"k": ["a", "b"]}}), "k:(a b)")]
#[case(json!({"range": {"n": {"gte": 1, "lt": 10}}}),
    "ApproximateScoreQuery(originalQuery=IndexOrDocValuesQuery(indexQuery=n:[1 TO 9], dvQuery=n:[1 TO 9]), \
     approximationQuery=Approximate(n:[1 TO 9]))")]
#[case(json!({"range": {"k": {"gte": "a"}}}), "IndexOrDocValuesQuery(indexQuery=k:[a TO *], dvQuery=k:[a TO *])")]
#[case(json!({"range": {"plain": {"gte": "a"}}}), "plain:[a TO *]")]
#[case(json!({"range": {"t": {"gte": "a"}}}), "t:[a TO *]")]
#[case(json!({"terms": {"low": ["B", "a", "b"]}}), "low:(a b)")]
#[case(json!({"match": {"k": {"query": " ", "analyzer": "whitespace"}}}),
    "MatchNoDocsQuery(\"Matching no documents because no terms present\")")]
#[case(json!({"exists": {"field": "k"}}), "ConstantScore(FieldExistsQuery [field=k])")]
#[case(json!({"match": {"t": "Quick"}}), "t:quick")]
#[case(json!({"match": {"t": {"query": "quick fox", "operator": "and"}}}), "+t:quick +t:fox")]
#[case(json!({"match": {"t": {"query": "quick fox", "minimum_should_match": 2}}}), "(t:quick t:fox)~2")]
#[case(json!({"match": {"k": "a"}}), "ConstantScore(k:a)")]
#[case(json!({"match": {"t": {"query": "quikc foz", "fuzziness": 1, "operator": "and"}}}), "+t:quikc~1 +t:foz~1")]
#[case(json!({"bool": {"must": [{"match_bool_prefix": {"t": {"query": "quikc bro", "fuzziness": 1}}}]}}), "+(t:quikc~1 t:bro*)")]
#[case(json!({"match_phrase": {"t": "quick fox"}}), "t:\"quick fox\"")]
#[case(json!({"bool": {"must": [{"match": {"t": "quick"}}], "filter": [{"term": {"k": "a"}}],
    "should": [{"term": {"k": "b"}}], "must_not": [{"term": {"k": "c"}}]}}),
    "+t:quick -ConstantScore(k:c) ConstantScore(k:b) #ConstantScore(k:a)")]
#[case(json!({"bool": {"must": [{"match": {"t": "quick fox"}}], "boost": 2}}), "(+(t:quick t:fox))^2.0")]
#[case(json!({"bool": {"should": [{"bool": {"must": [{"term": {"k": "a"}}, {"term": {"t": "x"}}]}}, {"match_all": {}}],
    "minimum_should_match": 1}}),
    "((+ConstantScore(k:a) +t:x) ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*)))~1")]
#[case(json!({"constant_score": {"filter": {"term": {"k": "a"}}, "boost": 2}}), "(ConstantScore(ConstantScore(k:a)))^2.0")]
#[case(json!({"prefix": {"k": "a"}}), "k:a*")]
#[case(json!({"wildcard": {"k": "a*b"}}), "k:a*b")]
#[case(json!({"script_score": {"query": {"term": {"k": "a"}}, "script": {"lang": "knn", "source": "knn_score"}}}),
    "script_score (ConstantScore(k:a), knn_score)")]
fn queries_are_shown_as_lucene_shows_them(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}
