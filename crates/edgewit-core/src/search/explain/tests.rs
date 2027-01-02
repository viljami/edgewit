use rstest::rstest;
use serde_json::{Value, json};
use tantivy::query::Explanation;

use super::{executed, tree};
use crate::{search::tests::recorded::Texts, similarity::whole};

#[test]
fn a_tree_shows_counts_as_whole_numbers_and_every_details_list() {
    let mut idf = Explanation::new(
        "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:",
        0.5,
    );
    idf.add_detail(whole("n, number of documents containing term", 2));
    idf.add_detail(whole("N, total number of documents with field", 3));
    idf.add_const("boost", 2.0);

    assert_eq!(
        tree(&idf),
        json!({"value": 0.5, "description": "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:", "details": [
            {"value": 2, "description": "n, number of documents containing term", "details": []},
            {"value": 3, "description": "N, total number of documents with field", "details": []},
            {"value": 2.0, "description": "boost", "details": []},
        ]})
    );
}

/// Descriptions that OpenSearch 3.10.1 gave.
#[rstest]
#[case(json!({"multi_match": {"query": "cat", "fields": ["t", "u"], "type": "cross_fields"}}), false, "No matching clause")]
#[case(json!({"match_phrase": {"t": "quick fox"}}), false, "no matching phrase")]
#[case(json!({"match_phrase": {"t": "quick cat"}}), false, "no matching terms")]
#[case(json!({"match_phrase": {"t": "cat"}}), false, "no matching term")]
#[case(json!({"match_phrase": {"m": "silent night"}}), false, r#"SourceFieldMatchQuery (delegate query: [ #m:silent #m:night ], filter query: [ m:"silent night"]) doesn't match id 0"#)]
#[case(json!({"match_phrase": {"m": "nights"}}), false, "ConstantScore(m:nights) doesn't match id 0")]
#[case(json!({"match_phrase": {"e": "runs dog"}}), false, "no matching phrase")]
#[case(json!({"match_phrase": {"e": {"query": "runs dog", "analyzer": "standard"}}}), false, "no matching terms")]
#[case(json!({"match_phrase": {"k": "z"}}), false, "ConstantScore(k:z) doesn't match id 0")]
#[case(json!({"match_phrase": {"zz": "a b"}}), false, "unmapped fields [zz]")]
#[case(json!({"match_phrase_prefix": {"t": "quick fo"}}), false, "no matching phrase")]
#[case(json!({"term": {"t": "cat"}}), false, "no matching term")]
#[case(json!({"term": {"k": "z"}}), false, "ConstantScore(k:z) doesn't match id 0")]
#[case(json!({"match": {"t": "cat"}}), false, "no matching term")]
#[case(json!({"match": {"m": "cat"}}), false, "ConstantScore(m:cat) doesn't match id 0")]
#[case(json!({"function_score": {"query": {"match": {"t": "cat"}}, "weight": 2}}), false, "no matching term")]
#[case(json!({"boosting": {"positive": {"match": {"t": "cat"}}, "negative": {"term": {"k": "z"}}, "negative_boost": 0.5}}), false, "no matching term")]
#[case(json!({"dis_max": {"queries": [{"match": {"t": "cat"}}, {"term": {"k": "z"}}]}}), false, "No matching clause")]
#[case(json!({"dis_max": {"queries": [{"match": {"t": "cat"}}]}}), false, "no matching term")]
#[case(json!({"multi_match": {"query": "cat", "fields": ["t", "u"]}}), false, "No matching clause")]
#[case(json!({"multi_match": {"query": "cat", "fields": ["t"]}}), false, "no matching term")]
#[case(json!({"range": {"n": {"gt": 7}}}), false, "Approximate(n:[8 TO 2147483647]) doesn't match id 0")]
#[case(json!({"range": {"n": {"gt": 3}}}), true, "Approximate(n:[4 TO 2147483647])")]
#[case(json!({"term": {"k": {"value": "z", "boost": 2}}}), false, "ConstantScore(k:z) doesn't match id 0")]
#[case(json!({"term": {"t": {"value": "cat", "boost": 2}}}), false, "no matching term")]
#[case(json!({"match_all": {"boost": 2}}), true, "*:*^2.0")]
#[case(json!({"bool": {"filter": [{"term": {"k": "a"}}]}}), true, "ConstantScore(k:a)^0.0")]
#[case(json!({"terms": {"n": [5, 6]}}), true, "n: [5, 6]")]
#[case(json!({"terms": {"n": [8, 6]}}), false, "n: [8, 6] doesn't match id 0")]
#[case(json!({"constant_score": {"filter": {"match": {"t": "cat cow"}}, "boost": 2}}), false, "ConstantScore(t:cat t:cow) doesn't match id 0")]
#[case(json!({"prefix": {"k": {"value": "z", "boost": 2}}}), false, "k:z* doesn't match id 0")]
#[case(json!({"prefix": {"k": {"value": "a", "boost": 2}}}), true, "k:a*^2.0")]
#[case(json!({"match": {"zz": {"query": "a", "boost": 2}}}), false, "unmapped fields [zz]")]
fn the_reason_is_the_one_of_opensearch(
    #[case] query: Value,
    #[case] matches: bool,
    #[case] description: &str,
) {
    let text = json!({"type": "text"});
    let properties = json!({
        "t": text, "u": text, "m": {"type": "match_only_text"}, "k": {"type": "keyword"}, "n": {"type": "integer"},
        "e": {"type": "text", "analyzer": "english"},
    });
    let texts = Texts::new(&json!({"mappings": {"properties": properties}}), &[], &[]);
    let document = json!({
        "t": "quick brown fox", "u": "slow", "m": "silent holy night", "k": "a", "n": 5, "e": "running wild dogs",
    });
    texts.write("0", &document);
    let (found, why) = texts.explained(&query, "0");
    assert_eq!((found, &why["description"]), (matches, &json!(description)));
}

#[rstest]
#[case::boosted("(t:a t:b)^2.0", "t:a t:b^2.0")]
#[case::parentheses_inside("((t:a) (t:b))^2.0", "(t:a) (t:b)^2.0")]
#[case::only_the_last_part_is_boosted("((t:a) t:b) (t:c)^2.0", "((t:a) t:b) (t:c)^2.0")]
#[case::only_the_first_part_is_boosted("(t:a)^2.0 (t:b)", "(t:a)^2.0 (t:b)")]
fn a_boost_stands_behind_a_whole_query_only(#[case] query: &str, #[case] shown: &str) {
    assert_eq!(executed(query), shown);
}

mod recorded;
