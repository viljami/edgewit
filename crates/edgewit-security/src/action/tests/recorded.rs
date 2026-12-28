//! What OpenSearch 3.10.1 itself asks for: `recorded/permissions.txt` has the permission that its security plugin says is
//! missing (`no permissions for [...]`) when a user without any role sends the request.
//!
//! OpenSearch names the first that is missing. `_cat/indices` and `_cat/segments` ask for others first than Edgewit
//! does, `DELETE /_ltr/_featureset/{name}` for the caches too, and are not in the file.

use super::{Access, classify};

#[test]
fn an_endpoint_needs_what_opensearch_says_is_missing() {
    let mut wrong = Vec::new();
    for line in include_str!("recorded/permissions.txt").lines() {
        let [method, path, action] = line.split(' ').collect::<Vec<_>>()[..] else {
            panic!("{line}: not a method, a path and an action");
        };
        let Access::Check(needed) = classify(method, path) else {
            panic!("{line}: nothing to check");
        };
        let mut actions = needed.cluster;
        actions.extend(needed.indices.iter().map(|(action, _)| *action));
        if !actions.contains(&action) {
            wrong.push(format!("{line}, but Edgewit asks for {actions:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
