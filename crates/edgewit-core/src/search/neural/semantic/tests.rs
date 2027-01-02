//! What a `neural` query on a `semantic` field becomes. The errors are those of OpenSearch 3.10.1.

use rstest::rstest;

use super::*;
use crate::{json_tree, mapping::Mappings};

fn info(embedding: &str, is_chunked: bool) -> Value {
    let mut embedding = json!({"type": embedding});
    if embedding["type"] == "knn_vector" {
        embedding["dimension"] = 2.into();
    }
    if is_chunked {
        json!({"properties": {"chunks": {"type": "nested", "properties": {"embedding": embedding}}}})
    } else {
        json!({"properties": {"embedding": embedding}})
    }
}

/// The index `name`, whose field `f` is a `kind`.
fn index(name: &str, kind: &str) -> IndexMeta {
    let semantic = |model: &str| json!({"type": "semantic", "model_id": model});
    let (vector, words) = ("knn_vector", "rank_features");
    let properties = match kind {
        "dense" => json!({"f": semantic("d"), "f_semantic_info": info(vector, false)}),
        "parts" => {
            let mut field = semantic("d");
            field["chunking"] = true.into();
            json!({"f": field, "f_semantic_info": info(vector, true)})
        }
        "sparse" => json!({"f": semantic("s"), "f_semantic_info": info(words, false)}),
        "analyzed" => {
            let mut field = semantic("s");
            field[ANALYZER] = "standard".into();
            json!({"f": field, "f_semantic_info": info(words, false)})
        }
        "other search model" => {
            let mut field = semantic("d");
            field["search_model_id"] = "e".into();
            json!({"f": field, "f_semantic_info": info(vector, false)})
        }
        "vector" => json!({"f": {"type": vector, "dimension": 2}}),
        "nothing" => json!({}),
        kind => json!({"f": {"type": kind}}),
    };
    let mut meta = IndexMeta::new(name).unwrap();
    meta.uuid = format!("{name}-id");
    meta.mappings = Mappings::parse(&json!({"properties": properties})).unwrap();
    meta
}

/// What the query with `params` becomes on an index whose field is a `kind`.
fn placed(kind: &str, params: &Value) -> Result<Value, String> {
    let clause = json!({"neural": {"f": params}});
    let node = json_tree::parse(&clause["neural"].to_string()).unwrap();
    let query = Neural::read(&node).unwrap();
    let searched = searched("f", &[index("a", kind)]).unwrap();
    let [searched] = searched.as_slice() else {
        panic!("{searched:?}");
    };
    let placed = searched.place(&query, clause.as_object().unwrap());
    placed
        .map(|placed| placed.whole().into())
        .map_err(|refused| refused.reason)
}

const EMBEDDING: &str = "f_semantic_info.embedding";
const PARTS: &str = "f_semantic_info.chunks.embedding";

#[rstest]
#[case::dense(
    "dense",
    json!({"query_text": "x", "k": 2, "boost": 2, "_name": "n"}),
    json!({"neural": {EMBEDDING: {"query_text": "x", "k": 2, "boost": 2, "_name": "n", "model_id": "d"}}}),
)]
#[case::own_model("dense", json!({"query_text": "x", "model_id": "m"}), json!({"neural": {EMBEDDING: {"query_text": "x", "model_id": "m"}}}))]
#[case::search_model("other search model", json!({"query_text": "x"}), json!({"neural": {EMBEDDING: {"query_text": "x", "model_id": "e"}}}))]
#[case::parts(
    "parts",
    json!({"query_text": "x", "k": 2, "boost": 2, "_name": "n"}),
    json!({"nested": {
        "path": "f_semantic_info.chunks", "score_mode": "max", "boost": 2, "_name": "n",
        "query": {"neural": {PARTS: {"query_text": "x", "k": 2, "model_id": "d"}}},
    }}),
)]
#[case::sparse("sparse", json!({"query_text": "x", "boost": 2}), json!({"neural_sparse": {EMBEDDING: {"query_text": "x", "boost": 2, "model_id": "s"}}}))]
#[case::tokens("sparse", json!({"query_text": "x", "query_tokens": {"a": 1}}), json!({"neural_sparse": {EMBEDDING: {"query_tokens": {"a": 1}}}}))]
#[case::own_analyzer(
    "sparse",
    json!({"query_text": "x", "semantic_field_search_analyzer": "simple"}),
    json!({"neural_sparse": {EMBEDDING: {"query_text": "x", "analyzer": "simple"}}}),
)]
#[case::analyzer("analyzed", json!({"query_text": "x"}), json!({"neural_sparse": {EMBEDDING: {"query_text": "x", "analyzer": "standard"}}}))]
#[case::model_over_analyzer("analyzed", json!({"query_text": "x", "model_id": "m"}), json!({"neural_sparse": {EMBEDDING: {"query_text": "x", "model_id": "m"}}}))]
#[case::tokens_over_analyzer("analyzed", json!({"query_tokens": {"a": 1}}), json!({"neural_sparse": {EMBEDDING: {"query_tokens": {"a": 1}}}}))]
fn the_query_goes_to_the_embeddings(
    #[case] kind: &str,
    #[case] params: Value,
    #[case] expected: Value,
) {
    assert_eq!(placed(kind, &params), Ok(expected));
}

#[rstest]
#[case::tokens("dense", json!({"query_text": "x", "query_tokens": {"a": 1}}), "Target field is a semantic field using a dense model. query_tokens is not supported since it is for the sparse model.")]
#[case::analyzer("dense", json!({"query_text": "x", "semantic_field_search_analyzer": "standard"}), "Target field is a semantic field using a dense model. semantic_field_search_analyzer is not supported since it is for the sparse model.")]
#[case::no_text("dense", json!({}), "Either query_text or query_image must be provided.")]
#[case::two_limits("dense", json!({"query_text": "x", "k": 1, "min_score": 1}), "Only one of k, max_distance, or min_score can be provided")]
#[case::limit("sparse", json!({"query_text": "x", "k": 2}), "Target field is a semantic field using a sparse model. [k] are not supported since they are for the dense model.")]
#[case::all_of_dense(
    "sparse",
    json!({"query_text": "x", "k": 2, "min_score": 1, "filter": {"match_all": {}}, "expand_nested_docs": true, "query_image": "x"}),
    "Target field is a semantic field using a sparse model. [filter, query_image, k, expand_nested_docs, min_score] are not supported since they are for the dense model."
)]
#[case::model_and_analyzer("sparse", json!({"query_text": "x", "model_id": "s", "semantic_field_search_analyzer": "standard"}), "query_tokens, model_id and semantic_field_search_analyzer can not coexist")]
#[case::model_and_tokens("sparse", json!({"query_tokens": {"a": 1}, "model_id": "s"}), "query_tokens, model_id and semantic_field_search_analyzer can not coexist")]
#[case::empty_analyzer("sparse", json!({"query_text": "x", "semantic_field_search_analyzer": ""}), "semantic_field_search_analyzer field can not be empty")]
#[case::empty_model("sparse", json!({"query_text": "x", "model_id": ""}), "model_id field can not be empty")]
#[case::empty_text("sparse", json!({"query_text": ""}), "query_text field can not be empty")]
#[case::nothing("sparse", json!({}), "Either query_text or query_tokens must be provided")]
fn what_the_model_does_not_know_is_refused(
    #[case] kind: &str,
    #[case] params: Value,
    #[case] expected: &str,
) {
    let expected = format!("Invalid neural query: {expected}");
    assert_eq!(placed(kind, &params), Err(expected));
}

/// The indices that are searched in the same way, for indices `a`, `b` and so on with fields of these `kinds`.
fn together(kinds: &[&str]) -> Result<Vec<String>, String> {
    let names = ["a", "b", "c", "d"];
    let metas: Vec<IndexMeta> = names
        .into_iter()
        .zip(kinds)
        .map(|(name, kind)| index(name, kind))
        .collect();
    let searched = searched("f", &metas).map_err(|refused| refused.reason)?;
    Ok(searched
        .into_iter()
        .map(|searched| searched.indices.concat())
        .collect())
}

#[rstest]
#[case::alike(&["dense", "dense"], &["ab"])]
#[case::some_in_parts(&["dense", "parts", "dense"], &["ac", "b"])]
#[case::other_model(&["dense", "other search model"], &["a", "b"])]
#[case::not_everywhere(&["nothing", "sparse"], &["b"])]
#[case::vectors(&["vector", "vector"], &[])]
#[case::nowhere(&["nothing"], &[])]
fn indices_that_differ_get_queries_of_their_own(#[case] kinds: &[&str], #[case] expected: &[&str]) {
    let expected = expected.iter().map(ToString::to_string).collect();
    assert_eq!(together(kinds), Ok(expected));
}

#[rstest]
#[case::dense_and_sparse(
    &["dense", "sparse", "parts"],
    "Invalid neural query against the field f. Errors: The target semantic field should be either use a dense model or a sparse model in all the target indices. It is a dense model in the indices: [a/a-id], [c/c-id] while a sparse model in the indices: [b/b-id]"
)]
#[case::vectors_too(
    &["vector", "dense"],
    "Invalid neural query against the field f. Errors: The target field should be either a semantic field or a non-semantic field in all the target indices. It is a semantic field in the indices: [b/b-id] while not a semantic field in the indices [a/a-id]."
)]
#[case::text(
    &["dense", "text"],
    "Failed to process the neural query against the field f because its type is not supported. It should be one of [semantic,knn_vector]"
)]
fn fields_that_do_not_go_together_are_refused(#[case] kinds: &[&str], #[case] expected: &str) {
    assert_eq!(together(kinds), Err(expected.to_owned()));
}

#[test]
fn each_index_finds_its_own_query() {
    let query = |value: Value| value.as_object().unwrap().clone();
    let mut clause = query(json!({"neural": {"f": {"query_text": "x"}}}));
    let names = |names: &[&str]| names.iter().map(ToString::to_string).collect::<Vec<_>>();
    let queries = vec![
        (names(&["a", "b"]), query(json!({"match_all": {}}))),
        (names(&["c"]), query(json!({"exists": {"field": "x"}}))),
    ];
    by_index(&mut clause, queries);
    let node = json_tree::parse(&Value::from(clause).to_string()).unwrap();
    let Query::Refused(refused) = query::parse(&node).unwrap() else {
        panic!("one query for all indices");
    };
    let meta = |name: &str| IndexMeta::new(name).unwrap();
    let found = |name: &str| {
        let meta = meta(name);
        of_index(&refused.why, Some(Names::of(&meta)))
    };
    assert!(matches!(found("b"), Some(Query::MatchAll { .. })));
    assert!(
        matches!(found("c"), Some(Query::Exists { .. })),
        "{:?}",
        found("c")
    );
    assert_eq!(found("d"), Some(Query::MatchNone));
    assert_eq!(of_index(&refused.why, None), Some(Query::MatchNone));
}
