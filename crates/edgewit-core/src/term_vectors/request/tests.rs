use rstest::rstest;

use super::*;
use crate::json_tree;

fn read(body: &Value) -> Result<Request, IndexError> {
    let mut request = Request::default();
    request.read(&json_tree::parse(&body.to_string()).unwrap())?;
    Ok(request)
}

fn of_several(body: &str) -> Result<Vec<Request>, String> {
    let named = Request {
        index: Some("logs".to_owned()),
        ..Request::default()
    };
    let body = json_tree::parse(body).unwrap();
    several(named, ["b".to_owned(), "a".to_owned()], Some(&body)).map_err(|error| error.reason)
}

#[test]
fn a_body_says_what_is_asked_of_which_document() {
    let request = read(&json!({
        "_index": "logs", "_id": 7, "routing": "r", "version": "3", "version_type": "external",
        "fields": ["a", 1], "offsets": false, "positions": "false", "payloads": false, "termStatistics": true,
        "field_statistics": false, "per_field_analyzer": {"a": "keyword"}, "filter": {"min_doc_freq": 2},
    }))
    .unwrap();

    let expected = Request {
        index: Some("logs".to_owned()),
        id: Some("7".to_owned()),
        routing: Some("r".to_owned()),
        version: Some(3),
        version_type: Some("external".to_owned()),
        asked: Asked {
            fields: Some(vec!["a".to_owned(), "1".to_owned()]),
            places: Places {
                positions: false,
                offsets: false,
                payloads: false,
            },
            counts: Counts {
                of_fields: false,
                of_words: true,
            },
            analyzers: BTreeMap::from([("a".to_owned(), "keyword".to_owned())]),
            filter: Some(Filter {
                min_doc_freq: 2,
                ..Filter::default()
            }),
            document: None,
        },
    };
    assert_eq!(request, expected);
    assert_eq!(request.validate(), Ok(()));
}

#[rstest]
#[case::nothing(json!({}))]
#[case::no_fields(json!({"fields": []}))]
fn nothing_said_is_the_default(#[case] body: Value) {
    assert_eq!(read(&body).unwrap(), Request::default());
}

#[rstest]
#[case::document(json!({"doc": {"a": 1}, "fields": ["a"]}))]
#[case::filter(json!({"filter": {
    "max_num_terms": 1, "min_term_freq": 2, "max_term_freq": 3, "min_doc_freq": 4, "max_doc_freq": 5,
    "min_word_length": 6, "max_word_length": 7,
}}))]
#[case::the_other_way(json!({"offsets": false, "term_statistics": true, "perFieldAnalyzer": {"a": "b"}}))]
fn the_body_it_is_sent_on_with_asks_the_same(#[case] body: Value) {
    let asked = read(&body).unwrap().asked;

    assert_ne!(asked, Asked::default());
    assert_eq!(read(&asked.body()).unwrap().asked, asked);
}

#[rstest]
#[case::flag(json!({"offsets": 3}), "Current token (VALUE_NUMBER) not of boolean type")]
#[case::number(json!({"version": "x"}), "Current token (VALUE_STRING) not of long type")]
#[case::null(json!({"_id": null}), "Can't get text on a VALUE_NULL")]
#[case::filter(json!({"filter": 3}), "failed to parse term vectors request. field [filter] must be an object")]
#[case::no_words(
    json!({"filter": {"max_num_terms": 0}}),
    "failed to parse term vectors request. [max_num_terms] must be above 0"
)]
#[case::analyzers(
    json!({"per_field_analyzer": 3}),
    "failed to parse term vectors request. field [per_field_analyzer] must be an object"
)]
#[case::analyzer(
    json!({"per_field_analyzer": {"a": 3}}),
    "expecting the analyzer at [a] to be a String, but found [class java.lang.Integer] instead"
)]
#[case::document(json!({"doc": 3}), "failed to parse term vectors request. field [doc] must be an object")]
#[case::id_after(
    json!({"_id": "1", "doc": {}}),
    "failed to parse term vectors request. either [id] or [doc] can be specified, but not both!"
)]
fn values_of_another_type_are_refused(#[case] body: Value, #[case] expected: &str) {
    assert_eq!(read(&body).unwrap_err().reason, expected);
}

#[test]
fn a_document_before_an_id_is_refused_too() {
    let body = json_tree::parse(r#"{"doc": {}, "_id": "1"}"#).unwrap();
    let refused = Request::default().read(&body).unwrap_err();

    assert!(refused.reason.contains("but not both!"));
}

#[test]
fn parameters_count_for_what_comes_after_them() {
    let requests = of_several(
        r#"{"docs": [{"_id": "1"}, {"_id": "2", "_index": "x"}], "parameters": {"offsets": false}, "ids": ["a", 0]}"#,
    )
    .unwrap();

    let shown: Vec<_> = requests
        .iter()
        .map(|request| {
            let name = |name: &Option<String>| name.clone().unwrap_or_default();
            let offsets = request.asked.places.offsets;
            format!("{}/{} {offsets}", name(&request.index), name(&request.id))
        })
        .collect();
    assert_eq!(
        shown,
        [
            "logs/1 true",
            "x/2 true",
            "logs/0 false",
            "logs/a false",
            "logs/b false",
        ]
    );
}

#[test]
fn every_request_without_a_document_is_named() {
    let refused = of_several(r#"{"docs": [{}, {"_id": "1"}, {"offsets": true}]}"#).unwrap_err();

    assert_eq!(
        refused,
        "Validation Failed: 1: id or doc is missing;2: at multi term vectors for doc 0;3: id or doc is missing;\
         4: at multi term vectors for doc 2;"
    );
}
