use serde_json::json;

use super::{Counts, LISTED, Upload};

fn upload(id: usize, documents: u64, failed: u64, took: u64) -> Upload {
    let id = id.to_string();
    Upload {
        id,
        documents,
        failed,
        took,
    }
}

#[test]
fn uploads_are_listed_and_added_up() {
    let counts = Counts::default();
    counts.asked();
    counts.asked();
    counts.asked();
    counts.add(upload(1, 5, 2, 10));
    counts.add(upload(2, 3, 0, 4));
    assert_eq!(
        counts.shown("n"),
        json!({
            "total": {"request_count": 3, "upload": 8, "success": 6, "failed": 2, "duration": 14},
            "metrics": [
                {"node_id": "n", "id": "1", "type": "geojson", "upload": 5, "success": 3, "failed": 2, "duration": 10},
                {"node_id": "n", "id": "2", "type": "geojson", "upload": 3, "success": 3, "failed": 0, "duration": 4},
            ],
        })
    );
}

#[test]
fn only_the_latest_uploads_are_listed() {
    let counts = Counts::default();
    for id in 0..=LISTED {
        counts.add(upload(id, 1, 0, 0));
    }
    let shown = counts.shown("n");
    let listed = shown["metrics"].as_array().unwrap();
    assert_eq!(listed.len(), LISTED);
    assert_eq!(listed[0]["id"], "1");
    assert_eq!(shown["total"]["upload"], LISTED + 1);
}
