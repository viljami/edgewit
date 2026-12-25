//! Queries on several fields, as OpenSearch 3.10.1 shows them.

use rstest::rstest;
use serde_json::{Value, json};

use crate::{
    json_tree,
    mapping::Mappings,
    search::{describe::describe, query},
};

fn shown(body: &Value) -> String {
    let mappings = Mappings::parse(&json!({"properties": {
            "t": {"type": "text"},
            "u": {"type": "text", "norms": false},
            "m": {"type": "match_only_text"},
            "k": {"type": "keyword"},
            "byte": {"type": "byte"},
            "long": {"type": "long"},
            "unsigned": {"type": "unsigned_long"},
            "float": {"type": "float"},
            "half": {"type": "half_float"},
            "double": {"type": "double"},
            "scaled": {"type": "scaled_float", "scaling_factor": 100},
            "flag": {"type": "boolean"},
            "date": {"type": "date"},
            "nanos": {"type": "date_nanos"},
            "ip": {"type": "ip"},
            "wild": {"type": "wildcard"},
            "points": {"type": "integer", "doc_values": false},
            "address": {"type": "ip", "doc_values": false},
            "column": {"type": "short", "index": false},
            "word": {"type": "keyword", "index": false},
            "object": {"properties": {"a": {"type": "text"}, "b": {"type": "long", "doc_values": false}}}
        }})).expect("mappings");
    let node = json_tree::parse(&body.to_string()).expect("json");
    describe(&query::parse(&node).expect("query"), &mappings)
}

#[rstest]
#[case(json!({"bool":{"must":{"multi_match":{"fields":["t","u"],"query":"a b"}}}}), "+((t:a t:b) | (u:a u:b))")]
#[case(json!({"bool":{"must":{"multi_match":{"fields":["t"],"query":"a b"}}}}), "+(t:a t:b)")]
#[case(json!({"match_phrase":{"m":"a b"}}), r#"SourceFieldMatchQuery (delegate query: [ #m:a #m:b ], filter query: [ m:"a b"])"#)]
#[case(json!({"multi_match":{"boost":3,"fields":["t^2","u"],"query":"a b"}}), "(((t:a t:b)^2.0 | (u:a u:b)))^3.0")]
#[case(json!({"multi_match":{"boost":3,"fields":["t^2"],"query":"a b"}}), "((t:a t:b)^2.0)^3.0")]
#[case(json!({"multi_match":{"fields":["t","no"],"query":"a"}}), "t:a")]
#[case(json!({"multi_match":{"fields":["t","u"],"minimum_should_match":2,"query":"a b"}}), "(((t:a t:b)~2) | ((u:a u:b)~2))")]
#[case(json!({"multi_match":{"fields":["t","u"],"query":""}}), r#"(MatchNoDocsQuery("Matching no documents because no terms present") | MatchNoDocsQuery("Matching no documents because no terms present"))"#)]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a b","tie_breaker":0.3}}), "((t:a t:b) | (u:a u:b))~0.3")]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a b","type":"bool_prefix"}}), "((t:a t:b*) | (u:a u:b*))~1.0")]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a b","type":"most_fields"}}), "((t:a t:b) | (u:a u:b))~1.0")]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a b","type":"phrase"}}), r#"(t:"a b" | u:"a b")"#)]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a b","type":"phrase_prefix"}}), r#"(t:"a b*" | u:"a b*")"#)]
#[case(json!({"multi_match":{"fields":["t","u"],"query":"a","type":"cross_fields"}}), "blended(terms:[t:a, u:a])")]
#[case(json!({"multi_match":{"fields":["t"],"query":"a b"}}), "t:a t:b")]
#[case(json!({"multi_match":{"fields":["t^3","u"],"operator":"and","query":"a b","type":"cross_fields"}}), "+blended(terms:[t:a^3.0, u:a]) +blended(terms:[t:b^3.0, u:b])")]
fn fields(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}
