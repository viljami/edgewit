//! What a comparison with OpenSearch does not show of `script_score`: several segments, documents without a vector among
//! others, and what is Edgewit's alone.

use rstest::rstest;
use serde_json::{Value, json};

use crate::search::knn::tests::{Index, field};

/// A `script_score` around `query` with the vectors of `v` from [0], and more `params`.
fn scored(query: &Value, params: Value) -> Value {
    let mut body = json!({"query": query, "script": {"lang": "knn", "source": "knn_score", "params": {
        "field": "v", "query_value": [0], "space_type": "l1",
    }}});
    let Value::Object(params) = params else {
        panic!("parameters are an object");
    };
    for (name, value) in params {
        body[name] = value;
    }
    json!({"script_score": body})
}

/// Five documents in two segments; the second and the fourth have no vector.
fn index() -> Index {
    let index = Index::new(&field(1, json!({})));
    index.add(0, [json!({"v": [3], "k": "a"}), json!({"k": "a"})]);
    index.add(
        2,
        [
            json!({"v": [1], "k": "a"}),
            json!({"k": "b"}),
            json!({"v": [0], "k": "b"}),
        ],
    );
    index
}

#[rstest]
#[case::every(json!({"match_all": {}}), json!({}), &[(4, 1.0), (2, 0.5), (0, 0.25), (1, 0.0), (3, 0.0)])]
#[case::some(json!({"term": {"k": "a"}}), json!({}), &[(2, 0.5), (0, 0.25), (1, 0.0)])]
#[case::the_least_is_enough(json!({"match_all": {}}), json!({"min_score": 0.5}), &[(4, 1.0), (2, 0.5)])]
#[case::the_boost_comes_after(json!({"match_all": {}}), json!({"min_score": 0.5, "boost": 3}), &[(4, 3.0), (2, 1.5)])]
fn documents_get_the_score_of_their_vector(
    #[case] query: Value,
    #[case] params: Value,
    #[case] expected: &[(usize, f32)],
) {
    assert_eq!(
        index().query(&scored(&query, params)),
        Ok(expected.to_vec())
    );
}

#[test]
fn a_vector_without_a_direction_is_at_a_right_angle_to_all() {
    let query = json!({"script_score": {
        "query": {"term": {"k": "b"}},
        "script": {"lang": "knn", "source": "knn_score", "params": {
            "field": "v", "query_value": [2], "space_type": "cosinesimil",
        }},
    }});

    assert_eq!(index().query(&query), Ok(vec![(4, 0.5), (3, 0.0)]));
}

#[rstest]
#[case::language(json!({"script": "_score * 2"}),
    "[1:61] [script_score] script doesn't support values of type: VALUE_STRING")]
#[case::other_language(json!({"script": {"source": "_score * 2"}}),
    "[script_score] with a script in [painless] is not supported by Edgewit, which runs [knn_score] of [knn]")]
#[case::other_bits(json!({"script": {"lang": "knn", "source": "knn_score", "params": {
        "field": "v", "query_value": [0], "space_type": "hammingbit",
    }}}),
    "failed to create query: The space type [hammingbit] is not supported by Edgewit")]
#[case::a_boost_below_zero(json!({"boost": -1}), "Failed to build [script_score] after last required field arrived")]
#[case::bits_alone(json!({"script": {"lang": "knn", "source": "knn_score", "params": {
        "field": "v", "query_value": [0], "space_type": "hamming",
    }}}),
    "failed to create query: Incompatible field_type for hamming space. The data type should be [BINARY] but got FLOAT")]
#[case::no_list(json!({"script": {"lang": "knn", "source": "knn_score", "params": {
        "field": "v", "query_value": "AAAA", "space_type": "l2",
    }}}),
    "failed to create query: [query_value] must be a list of numbers")]
fn a_script_that_cannot_run_says_why(#[case] params: Value, #[case] why: &str) {
    let refused = index().query(&scored(&json!({"match_all": {}}), params));

    assert_eq!(refused.unwrap_err(), why);
}

/// OpenSearch lists the types in another order each time it starts.
#[test]
fn bits_are_measured_in_no_space_of_numbers() {
    let index = Index::new(&field(8, json!({"data_type": "binary"})));
    let query = scored(&json!({"match_all": {}}), json!({}));

    assert_eq!(
        index.query(&query).unwrap_err(),
        "failed to create query: Incompatible field_type for l1 space. The data type should be [FLOAT, BYTE, HALF_FLOAT] \
         but got BINARY"
    );
}
