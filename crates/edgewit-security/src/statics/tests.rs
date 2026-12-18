//! The built-in roles and action groups.

use super::{action_groups, roles};

#[test]
fn opensearchs_built_in_roles_and_groups_are_all_there_and_static() {
    for name in [
        "all_access",
        "readall",
        "readall_and_monitor",
        "kibana_user",
        "kibana_server",
        "own_index",
        "manage_snapshots",
        "logstash",
    ] {
        assert!(roles()[name].is_static, "{name}");
    }
    for name in [
        "read",
        "write",
        "crud",
        "search",
        "index",
        "delete",
        "manage",
        "indices_all",
        "cluster_all",
        "cluster_monitor",
        "cluster_composite_ops",
        "cluster_composite_ops_ro",
        "manage_snapshots",
        "unlimited",
    ] {
        assert!(action_groups()[name].is_static, "{name}");
    }
}

#[test]
fn all_access_grants_everything() {
    let all_access = &roles()["all_access"];

    assert_eq!(all_access.cluster_permissions, ["*"]);
    assert_eq!(all_access.index_permissions[0].index_patterns, ["*"]);
    assert_eq!(all_access.index_permissions[0].allowed_actions, ["*"]);
}
