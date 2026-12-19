use serde_json::json;
use tantivy::query::Explanation;

use super::tree;

#[test]
fn a_tree_shows_counts_as_whole_numbers_and_every_details_list() {
    let mut idf = Explanation::new(
        "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:",
        0.5,
    );
    idf.add_const("n, number of documents containing term", 2.0);
    idf.add_const("N, total number of documents with field", 3.0);

    assert_eq!(
        tree(&idf),
        json!({"value": 0.5, "description": "idf, computed as log(1 + (N - n + 0.5) / (n + 0.5)) from:", "details": [
            {"value": 2, "description": "n, number of documents containing term", "details": []},
            {"value": 3, "description": "N, total number of documents with field", "details": []},
        ]})
    );
}
