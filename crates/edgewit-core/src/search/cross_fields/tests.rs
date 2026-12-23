use rstest::rstest;
use serde_json::{Value, json};

use super::{MultiMatch, blend, rewrite};
use crate::{
    create_body::CreateBody,
    json_tree,
    mapping::Mappings,
    search::query::{self, Query},
};

fn stands_for(options: &Value) -> Query {
    let mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text"}, "u": {"type": "text"}, "k": {"type": "keyword"},
        "named": {"type": "text", "analyzer": "standard"},
    }}))
    .unwrap();
    rewrite(&mappings, &parsed(options))
}

fn parsed(options: &Value) -> MultiMatch {
    let mut body = json!({"type": "cross_fields"});
    body.as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let node = json_tree::parse(&json!({ "multi_match": body }).to_string()).unwrap();
    let Query::MultiMatch(query) = query::parse(&node).unwrap() else {
        panic!("not a multi_match: {body}")
    };
    query
}

fn fields_of(query: &Query) -> Vec<(&str, f32)> {
    let Query::Blended(query) = query else {
        panic!("not blended: {query:?}")
    };
    let fields = query.fields.iter();
    fields
        .map(|(name, boost)| (name.as_str(), *boost))
        .collect()
}

#[rstest]
#[case::the_most_common_is_the_least_rare(&[1, 4, 2], 100, &[6, 4, 5])]
#[case::like_frequencies_weigh_the_same(&[3, 3], 100, &[3, 3])]
#[case::at_most_the_documents(&[8, 5], 5, &[5, 5])]
fn frequencies_are_blended(#[case] own: &[u64], #[case] most: u64, #[case] expected: &[u64]) {
    assert_eq!(blend(own, most), expected);
}

#[test]
fn a_word_is_one_clause_over_like_fields() {
    let options =
        json!({"query": "Will Smith", "fields": ["t^2", "u"], "operator": "and", "boost": 3});

    let Query::Bool(query) = stands_for(&options) else {
        panic!("not a bool")
    };

    assert_eq!(query.should, []);
    let fields: Vec<_> = query.must.iter().map(fields_of).collect();
    assert_eq!(fields, vec![vec![("t", 6.0), ("u", 3.0)]; 2]);
}

#[test]
fn fields_with_other_analyzers_are_searched_apart() {
    let options = json!({"query": "fox", "fields": ["t", "named", "u", "k"], "tie_breaker": 0.5});

    let Query::DisMax {
        queries,
        tie_breaker,
        ..
    } = stands_for(&options)
    else {
        panic!("not a dis_max")
    };

    assert_eq!(tie_breaker.to_bits(), 0.5_f32.to_bits());
    assert_eq!(queries.len(), 3);
    assert_eq!(fields_of(&queries[1]), [("t", 1.0), ("u", 1.0)]);
}

/// As in OpenSearch, fields with one normalizer are one group, whether or not they split words: the first one says.
#[rstest]
#[case::whole_first(["b", "a"], 1)]
#[case::words_first(["d", "c"], 2)]
fn fields_with_one_normalizer_are_searched_together(
    #[case] fields: [&str; 2],
    #[case] clauses: usize,
) {
    let whole = json!({"type": "keyword", "normalizer": "up"});
    let words = json!({"type": "keyword", "normalizer": "up", "split_queries_on_whitespace": true});
    let body = json!({
        "settings": {"analysis": {"normalizer": {"up": {"filter": "uppercase"}}}},
        "mappings": {"properties": {"a": whole, "b": words, "c": words, "d": whole}},
    });
    let mappings = CreateBody::parse(body.to_string().as_bytes())
        .unwrap()
        .mappings;
    let query = parsed(&json!({"query": "x y", "fields": fields, "operator": "and"}));

    let found = match rewrite(&mappings, &query) {
        Query::Bool(found) => found.must,
        word => vec![word],
    };

    assert_eq!(found.len(), clauses);
    for word in found {
        let Query::DisMax { queries, .. } = word else {
            panic!("not a word: {word:?}")
        };
        // No field splits it again.
        let analyzers = queries.iter().map(|query| match query {
            Query::Match(query) => query.analyzer.as_deref(),
            other => panic!("not a match: {other:?}"),
        });
        assert_eq!(analyzers.collect::<Vec<_>>(), [Some("keyword"); 2]);
    }
}

#[rstest]
#[case::finds_nothing(json!({}), json!({"ids": {"values": []}}))]
#[case::finds_all(json!({"zero_terms_query": "all"}), json!({"match_all": {}}))]
fn a_text_without_words(#[case] options: Value, #[case] expected: Value) {
    let mut query = json!({"query": "the", "fields": ["t", "u"], "analyzer": "stop"});
    query
        .as_object_mut()
        .unwrap()
        .extend(options.as_object().unwrap().clone());
    let expected = json_tree::parse(&expected.to_string()).unwrap();

    assert_eq!(stands_for(&query), query::parse(&expected).unwrap());
}
