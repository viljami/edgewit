use rstest::rstest;

use super::*;

#[test]
fn indices_are_a_table() {
    let rows = json!([{
        "health": "green", "status": "open", "index": "a", "uuid": "u", "pri": "1", "rep": "0",
        "docs.count": "2", "docs.deleted": "0", "store.size": "8kb", "pri.store.size": "8kb",
    }]);
    let table = indices(&rows).unwrap();
    let (first, rest) = table.split_once('\n').unwrap();
    assert!(first.starts_with("row,health,status,index,uuid,pri(number of primary shards),"));
    assert_eq!(rest, "1,green,open,a,u,1,0,2,0,8kb,8kb\n");
    assert_eq!(indices(&json!([])), None);
}

#[test]
fn a_tool_says_what_it_did_not_find() {
    let said = "There were no results searching the index parameter ";
    assert_eq!(no_indices("index", None), format!("{said}[null]."));
    let asked = "[\"a\"]".to_owned();
    assert_eq!(
        no_indices("index", Some(&asked)),
        format!("{said}[[\"a\"]].")
    );
}

#[test]
fn mappings_are_written_as_java_has_them() {
    let found = json!({"a": {
        "aliases": {},
        "mappings": {"properties": {"n": {"type": "integer"}, "t": {"copy_to": ["x", "y"], "type": "text"}}},
        "settings": {"index": {"number_of_shards": "1", "uuid": "u", "a": {"b": ["1", "2"]}}},
    }});
    let wanted = "index: a\n\nmappings:\n\
                  properties={n={type=integer}, t={copy_to=[x, y], type=text}}\n\n\n\
                  settings:\nindex.a.b=[1, 2]\nindex.number_of_shards=1\nindex.uuid=u\n\n\n";
    assert_eq!(mappings(&found).unwrap(), wanted);
    assert_eq!(mappings(&json!({})), None);
}

fn found() -> Value {
    json!({"hits": {"hits": [
        {"_index": "i", "_id": "1", "_score": 1.5, "_source": {"t": "a"}, "sort": [1]},
        {"_index": "i", "_id": "2", "_score": null, "_source": {"t": "b"}},
    ]}})
}

#[test]
fn each_hit_is_a_line() {
    let wanted = "{\"_id\":\"1\",\"_index\":\"i\",\"_score\":1.5,\"_source\":{\"t\":\"a\"}}\n\
                  {\"_id\":\"2\",\"_index\":\"i\",\"_score\":null,\"_source\":{\"t\":\"b\"}}\n";
    assert_eq!(hits(&found()), wanted);
}

#[rstest]
#[case::nothing(json!({"hits": {"hits": []}}), "")]
#[case::only_counts(json!({"hits": {"hits": []}, "aggregations": {"a": {"value": 1}}}), "{\"aggregations\":{\"a\":{\"value\":1}}}")]
fn a_search_can_find_no_hits(#[case] found: Value, #[case] text: &str) {
    assert_eq!(hits(&found), text);
}

#[test]
fn counts_follow_the_hits() {
    let mut found = found();
    found["aggregations"] = json!({"a": {"value": 1}});
    let text = hits(&found);
    assert!(
        text.ends_with("}\n\n{\"aggregations\":{\"a\":{\"value\":1}}}"),
        "{text}"
    );
}

#[test]
fn documents_are_a_context() {
    let wanted = "_id: 1\n_source: {\"t\":\"a\"}\n_id: 2\n_source: {\"t\":\"b\"}\n";
    assert_eq!(context(&found()), wanted);
}
