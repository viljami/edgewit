use rstest::rstest;
use serde_json::json;

use super::*;

fn workflow(nodes: &[&str], edges: &[(&str, &str)]) -> Workflow {
    let nodes = nodes.iter().map(|id| json!({"id": id, "type": "noop"}));
    let edges = edges.iter().map(|(a, b)| json!({"source": a, "dest": b}));
    let value = json!({"nodes": nodes.collect::<Vec<_>>(), "edges": edges.collect::<Vec<_>>()});
    Workflow::parse(&value).unwrap()
}

#[rstest]
#[case::as_written(&["b", "a"], &[], &["b", "a"])]
#[case::after_its_source(&["b", "a"], &[("a", "b")], &["a", "b"])]
#[case::after_all_sources(&["d", "a", "b", "c"], &[("a", "d"), ("b", "c"), ("c", "d")], &["a", "b", "c", "d"])]
#[case::an_edge_twice(&["a", "b"], &[("a", "b"), ("a", "b")], &["a", "b"])]
fn nodes_have_an_order(
    #[case] nodes: &[&str],
    #[case] edges: &[(&str, &str)],
    #[case] sorted: &[&str],
) {
    let workflow = workflow(nodes, edges);
    let ids: Vec<&str> = sort(&workflow)
        .unwrap()
        .iter()
        .map(|node| node.id.as_str())
        .collect();
    assert_eq!(ids, sorted);
}

#[rstest]
#[case::twice(&["a", "a"], &[], "Duplicate node id a.")]
#[case::from_nowhere(&["a"], &[("b", "a")], "Edge source b does not correspond to a node.")]
#[case::to_nowhere(&["a"], &[("a", "b")], "Edge destination b does not correspond to a node.")]
#[case::to_itself(&["a"], &[("a", "a")], "Edge connects node a to itself.")]
#[case::no_first(&["a", "b"], &[("a", "b"), ("b", "a")], "No start node detected: all nodes have a predecessor.")]
#[case::a_circle(&["a", "b", "c"], &[("a", "b"), ("b", "c"), ("c", "b")], "Cycle detected: [b->c, c->b]")]
fn some_have_none(#[case] nodes: &[&str], #[case] edges: &[(&str, &str)], #[case] reason: &str) {
    assert_eq!(
        sort(&workflow(nodes, edges)).unwrap_err(),
        Refusal::bad(reason)
    );
}
