use std::time::Duration;

use serde_json::json;

use super::body;
use crate::cluster::tasks::{Pending, Priority};

#[test]
fn a_task_reads_as_opensearch_lists_it() {
    let task = Pending {
        insert_order: 101,
        priority: Priority::Urgent,
        source: "create-index [foo_9], cause [api]".to_owned(),
        executing: true,
        time_in_queue: Duration::from_millis(1500),
    };
    assert_eq!(
        body(&[task]),
        json!({"tasks": [{
            "insert_order": 101,
            "priority": "URGENT",
            "source": "create-index [foo_9], cause [api]",
            "executing": true,
            "time_in_queue_millis": 1500,
            "time_in_queue": "1.5s",
        }]})
    );
}
