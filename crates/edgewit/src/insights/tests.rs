//! What the tests of the top searches share.

use serde_json::json;

use super::{
    Asked,
    cost::Usage,
    record::{Cost, Record, Who},
};

/// A search of `a` and `b*` that took `latency` and cost `usages`.
pub(super) fn record(latency: u64, usages: Vec<Usage>) -> Record {
    let asked = Asked::count("a,b*", &r#"{ "size": 1 }"#.into());
    let answer = json!({"_shards": {"total": 3}});
    let who = Who {
        node: "n".to_owned(),
        group: "g".to_owned(),
        ..Who::default()
    };
    Record::new(
        &asked,
        who,
        (Cost::new(latency, usages), Some(&answer)),
        100,
    )
}
