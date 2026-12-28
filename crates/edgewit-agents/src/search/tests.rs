use rstest::rstest;

use super::*;

fn params(pairs: &[(&str, &str)]) -> Params {
    let pairs = pairs.iter();
    pairs
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[rstest]
#[case::a_list(&[("indices", r#"["a","b"]"#)], &["a", "b"])]
#[case::one_name(&[("indices", " a ")], &["a"])]
#[case::blank(&[("indices", " ")], &[])]
#[case::none(&[], &[])]
fn names_are_read(#[case] given: &[(&str, &str)], #[case] found: &[&str]) {
    assert_eq!(names(&params(given), "indices"), found);
}

#[rstest]
#[case::by_themselves(&[("index", "a"), ("query", r#"{"size":1}"#)])]
#[case::in_the_input(&[("input", r#"{"index":"a","query":{"size":1}}"#)])]
#[case::as_text_in_the_input(&[("input", r#"{"index":"a","query":"{\"size\":1}"}"#)])]
#[case::over_those_by_themselves(&[("input", r#"{"index":"a","query":{"size":1}}"#), ("index", "b"), ("query", "{}")])]
#[case::beside_another_input(&[("input", r#"{"index":"b"}"#), ("index", "a"), ("query", r#"{"size":1}"#)])]
fn a_search_is_written(#[case] given: &[(&str, &str)]) {
    let wanted = Search {
        index: "a".to_owned(),
        body: json!({"size": 1}),
    };
    assert_eq!(written(&params(given)).unwrap(), wanted);
}

#[rstest]
#[case::nothing(&[], "Missing: both 'index' and 'query'")]
#[case::no_index(&[("query", "{}")], "Missing: 'index'")]
#[case::no_query(&[("index", "a")], "Missing: 'query'")]
#[case::an_input_without_json(&[("input", "{a")], "Invalid JSON format in input parameter")]
#[case::a_query_without_json(&[("index", "a"), ("query", "{a")], "ParsingException[Invalid query format]: ")]
fn a_search_that_cannot_be_read_is_refused(#[case] given: &[(&str, &str)], #[case] why: &str) {
    let reason = written(&params(given)).unwrap_err().reason;
    assert!(reason.contains(why), "{reason}");
}

#[test]
fn a_query_that_cannot_be_used_is_a_parsing_exception() {
    let refusal = invalid("why");
    assert_eq!((refusal.status, refusal.kind), (400, "parsing_exception"));
}

const MADE: [(&str, &str); 3] = [("index", "a"), ("embedding_field", "f"), ("model_id", "m")];

#[rstest]
#[case::vectors(Means::Vectors, &[], json!({
    "query": {"neural": {"f": {"query_text": "q", "model_id": "m", "k": 10}}}, "size": 2,
}))]
#[case::words(Means::Words, &[], json!({
    "query": {"neural_sparse": {"f": {"query_text": "q", "model_id": "m"}}}, "size": 2,
}))]
#[case::how_many(Means::Vectors, &[("k", "3"), ("doc_size", "4"), ("source_field", r#"["t"]"#)], json!({
    "query": {"neural": {"f": {"query_text": "q", "model_id": "m", "k": 3}}}, "size": 4, "_source": ["t"],
}))]
#[case::in_parts(Means::Words, &[("nested_path", "p")], json!({
    "query": {"nested": {"path": "p", "score_mode": "max", "query":
        {"neural_sparse": {"f": {"query_text": "q", "model_id": "m"}}}}},
    "size": 2,
}))]
fn texts_that_mean_the_same_are_searched(
    #[case] means: Means,
    #[case] more: &[(&str, &str)],
    #[case] body: Value,
) {
    let mut made = params(&MADE);
    made.extend(params(more));
    let found = meaning(means, &made, &params(&[("input", "q")])).unwrap();
    assert_eq!((found.index.as_str(), found.body), ("a", body));
}

#[test]
fn another_index_can_be_asked_for() {
    let asked = params(&[("input", "q"), ("index", "b")]);
    let found = meaning(Means::Words, &params(&MADE), &asked).unwrap();
    assert_eq!(found.index, "b");
}

#[rstest]
#[case::no_input(&MADE, "", "[input] is null or empty, can not process it.")]
#[case::no_field(&[("index", "a"), ("model_id", "m")], "q", "Parameter [embedding_field] and [model_id] can not be null or empty.")]
#[case::no_model(&[("index", "a"), ("embedding_field", "f")], "q", "Parameter [embedding_field] and [model_id] can not be null or empty.")]
#[case::no_index(&[("embedding_field", "f"), ("model_id", "m")], "q", "[index] is missing")]
#[case::no_number(&[("index", "a"), ("embedding_field", "f"), ("model_id", "m"), ("k", "x")], "q", "[k] must be a number, but is [x]")]
fn a_search_for_a_meaning_needs(
    #[case] made: &[(&str, &str)],
    #[case] input: &str,
    #[case] why: &str,
) {
    let asked = params(&[("input", input)]);
    let refusal = meaning(Means::Vectors, &params(made), &asked).unwrap_err();
    assert_eq!(refusal.reason, why);
}

#[rstest]
#[case::unless_it_says_so(None, Some(Means::Vectors))]
#[case::vectors(Some("neural"), Some(Means::Vectors))]
#[case::words(Some("neural_sparse"), Some(Means::Words))]
#[case::unknown(Some("bm25"), None)]
fn documents_for_an_answer_are_found_by(#[case] kind: Option<&str>, #[case] means: Option<Means>) {
    let mut made = params(&[("embedding_model_id", "e")]);
    made.extend(kind.map(|kind| ("query_type".to_owned(), kind.to_owned())));
    let found = for_answer(&made).ok();
    assert_eq!(found.as_ref().map(|(means, _)| *means), means);
    assert!(found.is_none_or(|(_, made)| made["model_id"] == "e"));
}

#[rstest]
#[case::unless_it_says_so(&[], true)]
#[case::on(&[("enable_content_generation", "true")], true)]
#[case::off(&[("enable_content_generation", "false")], false)]
fn a_model_is_asked_for_an_answer(#[case] made: &[(&str, &str)], #[case] asked: bool) {
    assert_eq!(is_answered(&params(made)), asked);
}
