//! Queries that look for a field, and those on a field that is not there, as OpenSearch 3.10.1 shows them.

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
#[case(json!({"exists":{"field":"_id"}}), "ConstantScore(*:*)")]
#[case(json!({"exists":{"field":"column"}}), "ConstantScore(FieldExistsQuery [field=column])")]
#[case(json!({"exists":{"field":"object"}}), "ConstantScore(FieldExistsQuery [field=object.a] _field_names:object.b)")]
#[case(json!({"exists":{"field":"object.*"}}), "ConstantScore(ConstantScore(FieldExistsQuery [field=object.a]) ConstantScore(_field_names:object.b))")]
#[case(json!({"exists":{"field":"points"}}), "ConstantScore(_field_names:points)")]
#[case(json!({"exists":{"field":"t"}}), "ConstantScore(FieldExistsQuery [field=t])")]
#[case(json!({"exists":{"field":"u"}}), "ConstantScore(_field_names:u)")]
fn exists(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"exists":{"field":"no"}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"fuzzy":{"no":"a"}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"match":{"no":{"boost":2,"query":"a"}}}), r#"MatchNoDocsQuery("unmapped fields [no]")"#)]
#[case(json!({"match":{"object":"a"}}), r#"MatchNoDocsQuery("unmapped fields [object]")"#)]
#[case(json!({"match_bool_prefix":{"no":"a"}}), r#"MatchNoDocsQuery("unmapped fields [no]")"#)]
#[case(json!({"match_phrase":{"no":"a b"}}), r#"MatchNoDocsQuery("unmapped fields [no]")"#)]
#[case(json!({"match_phrase_prefix":{"no":"a"}}), r#"MatchNoDocsQuery("unmapped fields [no]")"#)]
#[case(json!({"multi_match":{"fields":["no","none"],"query":"a"}}), r#"MatchNoDocsQuery("unmapped fields []")"#)]
#[case(json!({"nested":{"ignore_unmapped":true,"path":"no","query":{"match_all":{}}}}), r#"MatchNoDocsQuery("")"#)]
#[case(json!({"prefix":{"no":"a"}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"range":{"no":{"gte":1}}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"regexp":{"no":"a"}}), "no:/a/")]
#[case(json!({"term":{"no":{"boost":2,"value":"a"}}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"term":{"object":"a"}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"terms":{"k":[]}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"terms":{"no":["a"]}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"wildcard":{"no":"a"}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
fn unmapped_fields(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"ids":{"values":["b","a-b","12"]}}), "_id:([fe 12] [ff 61 2d 62] [ff 62])")]
#[case(json!({"ids":{"values":[]}}), r#"MatchNoDocsQuery("User requested "match_none" query.")"#)]
#[case(json!({"prefix":{"wild":"ab"}}), r#"WildcardMatchingQuery(wild:"ab*")"#)]
#[case(json!({"regexp":{"wild":{"boost":2,"value":"a.*b"}}}), r#"(WildcardMatchingQuery(wild:"/a.*b/"))^2.0"#)]
#[case(json!({"term":{"_id":"abcd"}}), "_id:([69 b7 1d])")]
#[case(json!({"term":{"wild":"hello"}}), r#"WildcardMatchingQuery(wild:"hello")"#)]
#[case(json!({"terms":{"_id":["2","1"]}}), "_id:([fe 1f] [fe 2f])")]
#[case(json!({"terms":{"wild":["a","b"]}}), r#"WildcardMatchingQuery(wild:"a|b")"#)]
#[case(json!({"wildcard":{"wild":"h*"}}), r#"WildcardMatchingQuery(wild:"h*")"#)]
fn ids_and_wildcards(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}

#[rstest]
#[case(json!({"bool":{"boost":2,"must_not":[{"term":{"k":"a"}},{"term":{"t":"b"}}]}}), "(-ConstantScore(k:a) -t:b #*:*)^2.0")]
#[case(json!({"bool":{"boost":3}}), "(ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*)))^3.0")]
#[case(json!({"bool":{"filter":{"bool":{"must_not":{"term":{"t":"b"}}}}}}), "#(-t:b #*:*)")]
#[case(json!({"bool":{"must":{"bool":{}}}}), "+ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*))")]
#[case(json!({"bool":{}}), "ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*))")]
#[case(json!({"dis_max":{"queries":[{"bool":{}}]}}), "(ApproximateScoreQuery(originalQuery=*:*, approximationQuery=Approximate(*:*)))")]
fn empty_queries(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(shown(&body), expected);
}
