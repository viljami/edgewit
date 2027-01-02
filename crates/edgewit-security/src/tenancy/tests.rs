//! Which index a Dashboards request runs on, as the plugin's multitenancy handler decides it.

use std::collections::{BTreeMap, BTreeSet};

use rstest::rstest;

use super::{Dashboards, Decision, alias, decide, java_hash, tenant_of};
use crate::{
    SecurityConfig, Subject, fixtures,
    model::Tenant,
    privileges::{Privileges, Rules},
    user::User,
};

const ROLES: &str = r#"
hr_editor:
  tenant_permissions:
    - tenant_patterns: ["human_resources"]
      allowed_actions: ["kibana_all_write"]
    - tenant_patterns: ["global_tenant"]
      allowed_actions: ["kibana_all_read"]
"#;

const SEARCH: &str = "indices:data/read/search";
const INDEX: &str = "indices:data/write/index";

fn config() -> SecurityConfig {
    let mut config = fixtures::config("", ROLES, "", "");
    config
        .tenants
        .insert("human_resources".to_owned(), Tenant::default());
    config
        .tenants
        .insert("finance".to_owned(), Tenant::default());
    config
}

fn subject(config: &SecurityConfig, name: &str) -> Subject {
    let user = User {
        name: name.to_owned(),
        backend_roles: Vec::new(),
        attributes: BTreeMap::new(),
        security_roles: Vec::new(),
    };
    let roles = BTreeSet::from(["hr_editor".to_owned()]);
    let privileges = Privileges::compile(config, roles, &user, &Rules::default());
    Subject { user, privileges }
}

fn decision(tenant: Option<&str>, action: &str, name: &str) -> Decision {
    let config = config();
    let subject = subject(&config, "kirk");
    decide(
        (&config, &Dashboards::default()),
        &subject,
        tenant,
        (action, name),
        |index| (index == ".kibana_1").then(|| ".kibana".to_owned()),
    )
}

#[test]
fn the_hash_is_javas_string_hash_code() {
    assert_eq!(java_hash("admin_tenant"), -152_937_574);
    assert_eq!(java_hash("kirk"), 3_292_183);
    assert_eq!(java_hash(""), 0);
}

#[rstest]
#[case::named("admin_tenant", ".kibana_-152937574_admintenant")]
#[case::upper_case_and_spaces("Ünïcode Team 7", ".kibana_1584801962_ncodeteam7")]
fn the_alias_is_named_as_the_plugin_names_it(#[case] tenant: &str, #[case] expected: &str) {
    assert_eq!(alias(".kibana", Some(tenant)), expected);
}

#[rstest]
#[case::global_read(None, SEARCH, ".kibana", Decision::Allow)]
#[case::global_write_needs_write(
    None,
    INDEX,
    ".kibana",
    Decision::Deny("Insufficient privileges for tenant.")
)]
#[case::tenant_goes_to_its_index(
    Some("human_resources"),
    INDEX,
    ".kibana",
    Decision::Replace(".kibana_1592542611_humanresources".to_owned())
)]
#[case::private_goes_to_the_users_index(
    Some("__user__"),
    INDEX,
    ".kibana",
    Decision::Replace(".kibana_3292183_kirk".to_owned())
)]
#[case::tenant_without_a_grant(
    Some("finance"),
    SEARCH,
    ".kibana",
    Decision::Deny("Insufficient privileges for tenant.")
)]
#[case::own_tenant_index_by_name(
    Some("human_resources"),
    SEARCH,
    ".kibana_1592542611_humanresources",
    Decision::Allow
)]
#[case::own_tenant_concrete_index(
    Some("human_resources"),
    SEARCH,
    ".kibana_1592542611_humanresources_1",
    Decision::Allow
)]
#[case::another_tenants_index(
    Some("__user__"),
    SEARCH,
    ".kibana_1592542611_humanresources",
    Decision::Deny("Referenced index does not match requested tenant.")
)]
#[case::global_concrete_index(None, SEARCH, ".kibana_1", Decision::Allow)]
#[case::a_tenant_index_from_the_global_tenant(
    None,
    SEARCH,
    ".kibana_1592542611_humanresources",
    Decision::Deny("Referenced index does not match requested tenant (global tenant)")
)]
#[case::not_a_dashboards_index(Some("human_resources"), INDEX, "logs", Decision::Continue)]
fn a_request_is_decided(
    #[case] tenant: Option<&str>,
    #[case] action: &str,
    #[case] name: &str,
    #[case] expected: Decision,
) {
    assert_eq!(decision(tenant, action, name), expected);
}

#[test]
fn the_server_user_is_never_redirected() {
    let config = config();
    let subject = subject(&config, "kibanaserver");

    let decided = decide(
        (&config, &Dashboards::default()),
        &subject,
        Some("human_resources"),
        (INDEX, ".kibana"),
        |_| None,
    );

    assert_eq!(decided, Decision::Continue);
}

#[test]
fn nothing_changes_without_multitenancy() {
    let config = config();
    let subject = subject(&config, "kirk");
    let off = Dashboards {
        multitenancy_enabled: false,
        ..Dashboards::default()
    };

    let decided = decide(
        (&config, &off),
        &subject,
        Some("finance"),
        (INDEX, ".kibana"),
        |_| None,
    );

    assert_eq!(decided, Decision::Continue);
}

#[test]
fn the_private_tenant_can_be_turned_off() {
    let config = config();
    let subject = subject(&config, "kirk");
    let off = Dashboards {
        private_tenant_enabled: false,
        ..Dashboards::default()
    };

    let decided = decide(
        (&config, &off),
        &subject,
        Some("__user__"),
        (SEARCH, ".kibana"),
        |_| None,
    );

    assert_eq!(
        decided,
        Decision::Deny("The private tenant feature is disabled.")
    );
}

/// OpenSearch 3.10.1's answers to `tenantinfo`.
#[rstest]
#[case::a_tenant(".kibana_-152937574_admintenant", Some("admin_tenant"))]
#[case::a_user(".kibana_-1509574745_u", Some("__private__"))]
#[case::another_name_for_the_hash(".kibana_-152937574_admin", Some("__private__"))]
#[case::the_global_tenant(".kibana_1", None)]
#[case::an_index_behind_an_alias(".kibana_1509574745_u_1", None)]
#[case::no_hash(".kibana_x_u", None)]
#[case::another_index("logs_-152937574_admintenant", None)]
#[case::a_line_at_the_end(".kibana_-152937574_admintenant_", Some("admin_tenant"))]
#[case::no_name(".kibana_-152937574_", None)]
fn an_index_names_its_tenant(#[case] name: &str, #[case] expected: Option<&str>) {
    let tenants = ["admin_tenant".to_owned(), "test".to_owned()];
    assert_eq!(tenant_of(".kibana", name, tenants.iter()), expected);
}
