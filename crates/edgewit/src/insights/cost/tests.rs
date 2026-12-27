use axum::http::{HeaderMap, HeaderValue};

use super::{Costs, HEADER, Usage};

fn usage(node: &str, number: u64) -> Usage {
    Usage {
        node: node.to_owned(),
        number,
        nanos: number * 10,
        bytes: number * 100,
    }
}

#[test]
fn another_node_reads_each_part_that_one_wrote() {
    let costs = Costs::default();
    costs.add(usage("here", 1));
    costs.add(usage("here", 2));
    let mut headers = HeaderMap::new();
    costs.write(&mut headers);
    assert_eq!(costs.take(), []);

    costs.read("there", &headers);
    assert_eq!(costs.take(), [usage("there", 1), usage("there", 2)]);
}

#[test]
fn a_header_that_is_no_cost_is_nothing() {
    let costs = Costs::default();
    let mut headers = HeaderMap::new();
    for text in ["", "1,2", "1,2,3,4", "a,b,c"] {
        headers.append(HEADER, HeaderValue::from_static(text));
    }
    costs.read("there", &headers);
    assert_eq!(costs.take(), []);
}
