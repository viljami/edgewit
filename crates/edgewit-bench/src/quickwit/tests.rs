use super::*;

#[test]
fn documents_get_a_raw_request_copy() {
    let line = r#"{"@timestamp": 893964617, "request": "GET / HTTP/1.0", "status": 200}"#;
    let copied: Value = serde_json::from_str(&document(line).unwrap()).unwrap();
    assert_eq!(copied["request_raw"], "GET / HTTP/1.0");
    assert_eq!(copied["request"], "GET / HTTP/1.0");
    assert_eq!(copied["status"], 200);
    assert!(document("[1]").is_err());
}

#[test]
fn searches_name_the_raw_field() {
    let body =
        json!({"query": {"multi_match": {"query": "x", "fields": ["request", "request.raw"]}}});
    let renamed: Value = serde_json::from_str(&search_body(&body.to_string())).unwrap();
    assert_eq!(
        renamed["query"]["multi_match"]["fields"],
        json!(["request", "request_raw"])
    );
}

#[test]
fn the_index_maps_every_workload_field() {
    let body: Value = serde_json::from_str(&index_body(Kind::Logs)).unwrap();
    let names: Vec<&str> = body["doc_mapping"]["field_mappings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|field| field["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        [
            "@timestamp",
            "clientip",
            "request",
            "request_raw",
            "status",
            "size"
        ]
    );
}
