//! What the tests of workload management share.

use edgewit_workload::{asked::Asked, rule};
use serde_json::{Value, json};

use super::state::Workload;

/// Keeps a group called `name` with `fields` besides what every group has: its id, which is `name` too.
pub(super) fn keep(workload: &Workload, name: &str, fields: &Value) {
    let mut body =
        json!({"name": name, "resiliency_mode": "enforced", "resource_limits": {"cpu": 0.5}});
    for (key, value) in fields.as_object().expect("an object") {
        body[key] = value.clone();
    }
    let made = workload.change(|kept| {
        let asked = Asked::read(&body)?;
        kept.groups
            .create(asked, (name.to_owned(), 1), 100)
            .cloned()
    });
    made.expect("a group");
}

/// Keeps a rule with `attributes` for the group with the id `group`.
pub(super) fn keep_rule(workload: &Workload, group: &str, attributes: &Value) {
    let mut body = attributes.clone();
    body["description"] = json!("d");
    body["workload_group"] = json!(group);
    let made = workload.change(|kept| {
        let asked = rule::Asked::read(&body)?;
        let made = kept.rules.create(asked, &kept.groups, (String::new(), 100));
        made.cloned()
    });
    made.expect("a rule");
}
