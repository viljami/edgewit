//! What a request looks up once for all of its documents holds for each of them.

use super::*;

/// Every document goes to the shard that its id belongs to, whichever shards came before it in the request.
#[test]
fn documents_of_one_request_go_to_their_own_shards() {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let mut meta = IndexMeta::new("two").unwrap();
    meta.settings.number_of_replicas = 0;
    meta.settings.number_of_shards = 2;
    engine.catalog().create(meta).unwrap();
    let ids: Vec<String> = (0..20).map(|id| id.to_string()).collect();
    let lines: Vec<String> = ids
        .iter()
        .flat_map(|id| [format!(r#"{{"index":{{"_id":"{id}"}}}}"#), "{}".to_owned()])
        .collect();
    let lines: Vec<&str> = lines.iter().map(String::as_str).collect();
    let operations = parse(Some("two"), &lines).unwrap();
    execute(&engine, operations, true, &|_, _| Ok(())).unwrap();

    let meta = engine.index("two").unwrap();
    let mut used = std::collections::BTreeSet::new();
    for id in &ids {
        let shard = engine.shard_for(&meta, id).unwrap();
        assert!(shard.get(id).unwrap().is_some(), "document {id}");
        used.insert(shard.number());
    }
    assert_eq!(used.len(), 2);
}

/// 150 values in 900 more fields, whether or not the document may add fields to the mapping.
#[rstest]
#[case::may_add_fields(true)]
#[case::may_not(false)]
fn a_document_that_the_mapping_makes_too_large_is_refused(#[case] dynamic: bool) {
    let dir = tempfile::tempdir().unwrap();
    let engine = engine(dir.path());
    let targets: Vec<String> = (0..900).map(|n| format!("c{n}")).collect();
    let mapping = serde_json::json!({
        "dynamic": dynamic, "properties": {"a": {"type": "keyword", "copy_to": targets}},
    });
    let mut meta = IndexMeta::new("copies").unwrap();
    meta.mappings = Mappings::parse(&mapping).unwrap();
    meta.settings.number_of_replicas = 0;
    engine.catalog().create(meta).unwrap();
    let source = serde_json::json!({"a": vec!["x"; 150]}).to_string();
    let operations = parse(Some("copies"), &[r#"{"index":{"_id":"1"}}"#, &source]).unwrap();

    let items = execute(&engine, operations, false, &|_, _| Ok(())).unwrap();
    let error = items[0].result.as_ref().err().unwrap();
    assert_eq!(error.kind, ErrorKind::MapperParsingException);
    let copies = "The copy_to, fields, index_phrases and index_prefixes of the mapping make";
    assert!(error.reason.starts_with(copies), "{}", error.reason);
}
