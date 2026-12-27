use axum::http::Method;
use rstest::rstest;

use super::*;

#[rstest]
#[case::root("GET", "/", Some("main_action"))]
#[case::search("POST", "/logs/_search", Some("search_action"))]
#[case::slash("GET", "/logs/_search/", Some("search_action"))]
#[case::a_word_before_any_part("GET", "/_cat/indices", Some("cat_indices_action"))]
#[case::a_node("GET", "/_nodes/n1/usage", Some("nodes_usage_action"))]
#[case::its_metric("GET", "/_nodes/n1/usage/_all", Some("nodes_usage_action"))]
#[case::statistics("GET", "/_nodes/stats", Some("nodes_stats_action"))]
#[case::write("PUT", "/logs/_doc/1", Some("document_index_action"))]
#[case::another_method("DELETE", "/logs/_doc/1", Some("document_delete_action"))]
#[case::edgewits_own("GET", "/_edgewit/x/_changes", None)]
#[case::unknown("GET", "/a/b/c/d/e/f/g", None)]
fn a_request_has_the_name_opensearch_gives_it(
    #[case] method: &str,
    #[case] path: &str,
    #[case] expected: Option<&str>,
) {
    let method: Method = method.parse().unwrap();
    assert_eq!(names::of(&method, path), expected);
}

#[test]
fn every_line_of_the_names_is_read() {
    let lines = include_str!("names.txt").lines().map(|line| {
        let words: Vec<&str> = line.split(' ').collect();
        let [name, methods, path] = words.as_slice() else {
            panic!("{line}");
        };
        (*name, *methods, path.replace("{}", "x"))
    });
    for (name, methods, path) in lines {
        for method in methods.split(',') {
            let method: Method = method.parse().unwrap();
            assert!(
                names::of(&method, &path).is_some(),
                "{name} {method} {path}"
            );
        }
    }
}

#[test]
fn a_name_is_counted_once_for_each_call() {
    let usage = Usage::default();
    for name in ["search_action", "main_action", "search_action"] {
        usage.count(name);
    }
    let expected = serde_json::json!({"main_action": 1, "search_action": 2});
    assert_eq!(usage.shown(), expected);
}
