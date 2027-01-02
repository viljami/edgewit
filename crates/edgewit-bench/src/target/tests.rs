use super::*;

fn target(name: &str) -> Target {
    Target::defaults()
        .into_iter()
        .find(|target| target.name == name)
        .unwrap()
}

#[test]
fn opensearch_style_servers_use_the_index_path() {
    let opensearch = target("opensearch");
    assert_eq!(
        opensearch.search_url("http://b:2"),
        "http://b:2/logs/_search?request_cache=false"
    );
    let (delete, create, _) = target("edgewit").create_index(Layout::default());
    assert_eq!(delete, "http://localhost:9200/logs");
    assert_eq!(create, delete);
    assert_eq!(
        opensearch.search_body("{\"request.raw\":1}"),
        "{\"request.raw\":1}"
    );
}

#[test]
fn quickwit_uses_its_elastic_and_index_apis() {
    let quickwit = target("quickwit");
    assert_eq!(
        quickwit.search_url(quickwit.url()),
        "http://localhost:9202/api/v1/_elastic/logs/_search"
    );
    let (delete, create, body) = quickwit.create_index(Layout::default());
    assert_eq!(delete, "http://localhost:9202/api/v1/indexes/logs");
    assert_eq!(create, "http://localhost:9202/api/v1/indexes");
    assert!(body.contains("doc_mapping"));
    assert_eq!(
        quickwit.search_body("{\"request.raw\":1}"),
        "{\"request_raw\":1}"
    );
}

/// Edgewit, OpenSearch and Elasticsearch each keep the answer of a whole search, which is not what is measured.
#[test]
fn no_answer_comes_from_a_request_cache() {
    for name in ["edgewit", "opensearch", "elasticsearch"] {
        let searched = target(name).search_url("http://b:2");
        assert!(searched.ends_with("?request_cache=false"), "{searched}");
    }
}
