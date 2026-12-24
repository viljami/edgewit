use std::sync::Arc;

use rstest::rstest;

use super::*;
use crate::{
    catalog::{Catalog, IndexMeta},
    engine::Engine,
    error::ErrorKind,
    json_tree,
    mapping::Mappings,
    search::{self, request},
    shard::Change,
};

struct Index {
    _dir: tempfile::TempDir,
    engine: Engine,
}

/// The index `ts` of these documents by their `_id`: the terms in `k`, how many are needed in `n`.
fn index() -> Index {
    let dir = tempfile::tempdir().unwrap();
    let catalog = Arc::new(Catalog::open(dir.path()).unwrap());
    let engine = Engine::new(catalog, dir.path(), 15 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("ts").unwrap();
    meta.mappings = Mappings::parse(&json!({"properties": {
        "k": {"type": "keyword"}, "n": {"type": "long"}, "f": {"type": "double"}, "b": {"type": "boolean"},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    let documents = [
        ("two", json!({"k": ["a", "b"], "n": 2, "f": 1.9, "b": true})),
        (
            "least",
            json!({"k": ["a"], "n": [3, 1], "f": 2.0, "b": [true, false]}),
        ),
        ("zero", json!({"k": ["b"], "n": 0, "f": -1.0, "b": false})),
        ("none", json!({"k": ["x"], "n": 0, "f": 0.0, "b": false})),
        ("three", json!({"k": ["a", "b", "c"], "n": 3, "f": 9.0})),
        ("unsaid", json!({"k": ["a", "b"]})),
    ];
    for (id, source) in documents {
        let (_, shard) = engine.index_for("ts", id).unwrap();
        let change = |_: Option<_>| Ok(Change::Index(source.to_string()));
        shard.write(id, |_| change(None::<()>)).unwrap();
    }
    engine.refresh("ts").unwrap();
    Index { _dir: dir, engine }
}

impl Index {
    fn hits(&self, query: &Value) -> Result<Vec<String>, IndexError> {
        let (targets, _) = self.engine.search_targets("ts").unwrap();
        let node = json_tree::parse(&json!({"query": query}).to_string()).unwrap();
        let parsed = request::search(Some(&node), None, None)?;
        let found = search::search(&targets, &parsed)?;
        let ids = found.hits.iter().map(|hit| hit["_id"].as_str().unwrap());
        let mut ids: Vec<String> = ids.map(str::to_owned).collect();
        ids.sort();
        Ok(ids)
    }
}

fn asked(terms: &Value, needed: (&str, &Value)) -> Value {
    json!({"terms_set": {"k": {"terms": terms, needed.0: needed.1}}})
}

#[rstest]
#[case::whole("n", &["least", "two", "zero"])]
#[case::cut("f", &["two", "zero"])]
#[case::flags("b", &["least", "two", "zero"])]
fn a_field_says_how_many_terms(#[case] field: &str, #[case] expected: &[&str]) {
    let query = asked(
        &json!(["a", "b"]),
        ("minimum_should_match_field", &json!(field)),
    );
    assert_eq!(index().hits(&query).unwrap(), expected);
}

#[rstest]
#[case::given("params.num_terms", &["three", "two", "unsaid"])]
#[case::of_the_document("doc['n'].size() == 0 ? 2 : doc['n'].value", &["least", "two", "unsaid", "zero"])]
#[case::zero_is_one("0", &["least", "three", "two", "unsaid", "zero"])]
#[case::a_double("1.9", &["least", "three", "two", "unsaid", "zero"])]
#[case::nothing("doc['n'].size() == 1 ? 1 : null", &["three", "two", "zero"])]
#[case::a_field_that_is_not_there("doc.containsKey('q') ? 1 : 2", &["three", "two", "unsaid"])]
#[case::a_field_that_is("doc.containsKey('n') ? 2 : 1", &["three", "two", "unsaid"])]
fn a_script_says_how_many_terms(#[case] source: &str, #[case] expected: &[&str]) {
    let script = json!({"source": source});
    let query = asked(&json!(["a", "b"]), ("minimum_should_match_script", &script));
    assert_eq!(index().hits(&query).unwrap(), expected);
}

/// A term that is there twice counts twice.
#[test]
fn each_term_of_the_list_counts() {
    let query = asked(
        &json!(["a", "a"]),
        ("minimum_should_match_field", &json!("n")),
    );
    assert_eq!(index().hits(&query).unwrap(), ["least", "two"]);
}

#[test]
fn no_terms_match_nothing() {
    let query = asked(&json!([]), ("minimum_should_match_field", &json!("n")));
    assert_eq!(index().hits(&query).unwrap(), [""; 0]);
}

#[rstest]
#[case::unsaid(json!({"terms": ["a"]}), "failed to create query: No minimum should match has been specified")]
#[case::both(
    json!({"terms": ["a"], "minimum_should_match_field": "n", "minimum_should_match_script": {"source": "1"}}),
    "A field has already been specified. Cannot specify both a field and script"
)]
#[case::no_field(
    json!({"terms": ["a"], "minimum_should_match_field": "q"}),
    "failed to find minimum_should_match field [q]"
)]
#[case::no_source(
    json!({"terms": ["a"], "minimum_should_match_script": {}}),
    "must specify either [source] for an inline script or [id] for a stored script"
)]
#[case::stored(
    json!({"terms": ["a"], "minimum_should_match_script": {"id": "s"}}),
    "unable to find script [s] in cluster state"
)]
#[case::null(json!({"terms": null}), "[terms_set] unknown token [VALUE_NULL] after [terms]")]
#[case::null_term(json!({"terms": [null]}), "No value specified for terms query")]
#[case::list(json!({"terms": [["a"]]}), "[terms_set] unknown token [END_ARRAY] after [terms]")]
#[case::unknown(json!({"terms": ["a"], "x": 1}), "[terms_set] query does not support [x]")]
#[case::no_field_at_all(json!("a"), "[terms_set] unknown token [VALUE_STRING]")]
fn what_is_refused(#[case] body: Value, #[case] reason: &str) {
    let err = index()
        .hits(&json!({"terms_set": {"k": body}}))
        .unwrap_err();
    let shown = json!(err.reason).to_string();
    let cause = format!("{err:?}");
    assert!(
        err.reason == reason || cause.contains(reason),
        "{shown} {cause}"
    );
}

#[test]
fn a_second_field_is_refused() {
    let body = json_tree::parse(r#"{"k": {"terms": []}, "l": {"terms": []}}"#).unwrap();
    let err = parse(&body).unwrap_err();
    assert_eq!(
        (err.kind, err.reason.as_str()),
        (
            ErrorKind::ParsingException,
            "[terms_set] unknown token [FIELD_NAME]"
        )
    );
}

/// Security and nested queries ask which fields a query reads.
#[test]
fn it_reads_the_fields_of_its_script_too() {
    let read = |needed: Value| {
        let body = json!({"k": {"terms": ["a"], "minimum_should_match_script": needed}});
        let Query::TermsSet(query) = parse(&json_tree::parse(&body.to_string()).unwrap()).unwrap()
        else {
            panic!("another query");
        };
        query
            .fields()
            .into_iter()
            .map(str::to_owned)
            .collect::<Vec<_>>()
    };
    assert_eq!(
        read(json!({"source": "doc.containsKey('q') ? doc['n'].value : 1"})),
        ["k", "n", "q"]
    );
}
