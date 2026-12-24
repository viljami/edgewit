use rstest::rstest;

use super::*;
use crate::{catalog::Catalog, engine::Engine, json_tree, shard::Change};

/// Two documents of an index in two segments.
fn texts(dir: &std::path::Path) -> Engine {
    let catalog = Arc::new(Catalog::open(dir).unwrap());
    let engine = Engine::new(catalog, dir, 64 << 20);
    engine.recover().unwrap();
    let mut meta = IndexMeta::new("texts").unwrap();
    meta.settings.number_of_shards = 1;
    meta.mappings = Mappings::parse(&json!({"properties": {
        "t": {"type": "text", "term_vector": "with_positions"},
        "copy": {"type": "text", "term_vector": "yes"},
        "from": {"type": "keyword", "copy_to": "copy"},
        "plain": {"type": "match_only_text"},
        "wild": {"type": "wildcard"},
        "parts": {"type": "nested", "properties": {"t": {"type": "text", "term_vector": "yes"}}},
    }}))
    .unwrap();
    engine.catalog().create(meta).unwrap();
    for (id, source) in [("1", FIRST), ("2", r#"{"t": "a a a", "plain": "x x"}"#)] {
        let (_, shard) = engine.index_for("texts", id).unwrap();
        shard
            .write(id, |_| Ok(Change::Index(source.to_owned())))
            .unwrap();
        engine.refresh("texts").unwrap();
    }
    engine
}

const FIRST: &str =
    r#"{"t": "a b", "from": "x y", "plain": "x x", "wild": "w", "parts": [{"t": "z"}]}"#;

fn words(body: &Value) -> Value {
    let dir = tempfile::tempdir().unwrap();
    let engine = texts(dir.path());
    let mut request = Request::default();
    request
        .read(&json_tree::parse(&body.to_string()).unwrap())
        .unwrap();
    let source = match &request.asked.document {
        Some(document) => Value::Object(document.clone()).to_string(),
        None => FIRST.to_owned(),
    };
    let (meta, shard) = engine.read_index_routed("texts", "1", None).unwrap();
    of((&meta, &shard), &request.asked, ("1", &source)).unwrap()
}

#[test]
fn counts_are_those_of_every_segment() {
    let shown =
        words(&json!({"fields": ["t", "plain"], "term_statistics": true, "positions": false}));

    let expected = json!({
        "t": {
            "field_statistics": {"sum_doc_freq": 3, "doc_count": 2, "sum_ttf": 5},
            "terms": {
                "a": {"doc_freq": 2, "ttf": 4, "term_freq": 1},
                "b": {"doc_freq": 1, "ttf": 1, "term_freq": 1},
            },
        },
        // The index has each word of such a text once.
        "plain": {
            "field_statistics": {"sum_doc_freq": 2, "doc_count": 2, "sum_ttf": 2},
            "terms": {"x": {"doc_freq": 2, "ttf": 2, "term_freq": 2, "tokens": [
                {"start_offset": 0, "end_offset": 1}, {"start_offset": 2, "end_offset": 3},
            ]}},
        },
    });
    assert_eq!(shown, expected);
}

#[rstest]
#[case::those_that_keep_their_words(json!({}), &["copy", "t"])]
#[case::chosen(json!({"fields": ["from", "t"]}), &["from", "t"])]
#[case::a_pattern(json!({"fields": ["*"]}), &["copy", "from", "plain", "t"])]
#[case::copies_with_another_analyzer(json!({"per_field_analyzer": {"copy": "keyword"}}), &["copy", "t"])]
#[case::another_analyzer_chooses_none(json!({"per_field_analyzer": {"plain": "keyword"}}), &["copy", "t"])]
#[case::only_asked(
    json!({"doc": {"from": "x", "wild": "w", "t": "", "parts": {"t": "z"}, "new": "n"}}),
    &["copy", "from"]
)]
#[case::only_asked_and_chosen(json!({"doc": {"from": "x", "plain": "y"}, "fields": ["pl*"]}), &["plain"])]
fn fields_with_words(#[case] body: Value, #[case] expected: &[&str]) {
    let shown = words(&body);

    let names: Vec<&String> = shown.as_object().unwrap().keys().collect();
    assert_eq!(names, expected);
}

#[test]
fn a_document_that_the_index_would_refuse() {
    let dir = tempfile::tempdir().unwrap();
    let engine = texts(dir.path());
    let (meta, shard) = engine.read_index_routed("texts", "1", None).unwrap();
    let document = json!({"t": {"a": 1}});
    let asked = Asked {
        document: document.as_object().cloned(),
        ..Asked::default()
    };

    let refused = of((&meta, &shard), &asked, (ONLY_ASKED, &document.to_string())).unwrap_err();

    assert!(refused.reason.contains(ONLY_ASKED), "{}", refused.reason);
}
