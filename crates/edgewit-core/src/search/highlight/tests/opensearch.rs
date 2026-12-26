//! What OpenSearch 3.10.1 marks for the searches in `opensearch.json`, which the compat tests ask it again.

use serde_json::{Map, Value, json};

use super::{super::Marker, highlight, json_tree, query};
use crate::create_body::CreateBody;

#[test]
fn every_search_marks_what_opensearch_marks() {
    let all: Value = serde_json::from_str(include_str!("opensearch.json")).unwrap();
    let index = json!({"mappings": all["mappings"]}).to_string();
    let mappings = CreateBody::parse(index.as_bytes()).unwrap().mappings;
    let documents = all["documents"].as_array().unwrap();
    for search in all["searches"].as_array().unwrap() {
        let (options, sought) = (search[0].as_str().unwrap(), search[1].as_str().unwrap());
        let options = highlight(options).unwrap();
        let query = query::parse(&json_tree::parse(sought).unwrap()).unwrap();
        let marker = Marker::new(&options, &query, &mappings);

        let mut found = Map::new();
        for (id, document) in documents.iter().enumerate() {
            let mut hit = Map::new();
            marker.mark((document, 0), &mut hit).unwrap();
            if let Some(marked) = hit.remove("highlight") {
                found.insert(id.to_string(), marked);
            }
        }

        assert_eq!(Value::Object(found), search[2], "{} {sought}", search[0]);
    }
}
