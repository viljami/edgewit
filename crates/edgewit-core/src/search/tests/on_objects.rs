//! Queries of a field that holds fields of its own. OpenSearch 3.10.1 has no values there, so they find nothing.

use rstest::rstest;
use serde_json::{Value, json};

use crate::search::tests::recorded::Texts;

#[rstest]
fn a_query_of_an_object_finds_nothing(
    #[values("o", "n")] field: &str,
    #[values(
        json!({"term": {"F": {"value": "a", "case_insensitive": true}}}),
        json!({"prefix": {"F": "a"}}),
        json!({"wildcard": {"F": "a*"}}),
        json!({"regexp": {"F": "a"}}),
        json!({"fuzzy": {"F": "a"}}),
        json!({"range": {"F": {"gt": 1}}}),
        json!({"match_phrase_prefix": {"F": "a b"}}),
        json!({"match_bool_prefix": {"F": "a b"}}),
        json!({"query_string": {"query": "F:a*"}}),
        json!({"query_string": {"query": "F:/a/"}}),
        json!({"span_multi": {"match": {"prefix": {"F": "a"}}}}),
        json!({"span_multi": {"match": {"wildcard": {"F": "a*"}}}}),
        json!({"span_multi": {"match": {"regexp": {"F": "a"}}}}),
        json!({"span_multi": {"match": {"fuzzy": {"F": "a"}}}}),
        json!({"span_multi": {"match": {"range": {"F": {"gt": "a"}}}}}),
        json!({"span_term": {"F": "a"}}),
        json!({"multi_match": {"query": "ab", "fields": ["F"], "fuzziness": 1}}),
        json!({"more_like_this": {"fields": ["F"], "like": "a", "min_term_freq": 1, "min_doc_freq": 1}}),
        json!({"terms": {"F": ["a"]}}),
        json!({"match_phrase": {"F": "a b"}}),
        json!({"simple_query_string": {"query": "a*", "fields": ["F"]}}),
        json!({"intervals": {"F": {"prefix": {"prefix": "a"}}}})
    )]
    query: Value,
) {
    let body = json!({"mappings": {"properties": {
        "t": {"type": "text"},
        "o": {"properties": {"a": {"type": "keyword"}}},
        "n": {"type": "nested", "properties": {"a": {"type": "keyword"}}},
    }}});
    let texts = Texts::new(&body, &[], &["t"]);
    texts.write("1", &json!({"o": {"a": "a"}, "n": [{"a": "a"}]}));
    let query = query.to_string().replace('F', field);
    assert_eq!(texts.found(&serde_json::from_str(&query).unwrap()), "");
}
