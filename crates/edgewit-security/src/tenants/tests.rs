//! Which tenants a user reads and writes, as OpenSearch's `TenantPrivileges` decides it.

use std::collections::{BTreeMap, BTreeSet};

use rstest::rstest;

use super::{allows, map};
use crate::{
    SecurityConfig, Subject, fixtures,
    model::Tenant,
    privileges::{Privileges, Rules},
    user::User,
};

const ROLES: &str = r#"
human_resources:
  tenant_permissions:
    - tenant_patterns: ["hr"]
      allowed_actions: ["kibana_all_write"]
    - tenant_patterns: ["fin*"]
      allowed_actions: ["kibana_all_read"]
own_team:
  tenant_permissions:
    - tenant_patterns: ["team_${user.name}"]
      allowed_actions: ["kibana_all_write"]
"#;

fn config() -> SecurityConfig {
    let mut config = fixtures::config("", ROLES, "", "");
    for name in ["hr", "finance", "team_kirk", "team_spock"] {
        config.tenants.insert(name.to_owned(), Tenant::default());
    }
    config
}

fn subject(config: &SecurityConfig, roles: &[&str]) -> Subject {
    let user = User {
        name: "kirk".to_owned(),
        backend_roles: Vec::new(),
        attributes: BTreeMap::new(),
        security_roles: Vec::new(),
    };
    let roles: BTreeSet<String> = roles.iter().map(|&role| role.to_owned()).collect();
    let privileges = Privileges::compile(config, roles, &user, &Rules::default());
    Subject { user, privileges }
}

#[rstest]
#[case::write_grant_reads("hr", false, true)]
#[case::write_grant_writes("hr", true, true)]
#[case::read_grant_by_pattern_reads("finance", false, true)]
#[case::read_grant_does_not_write("finance", true, false)]
#[case::user_variable_matches_own("team_kirk", true, true)]
#[case::user_variable_not_another("team_spock", false, false)]
#[case::global_tenant_needs_a_grant("global_tenant", false, false)]
#[case::undefined_tenant("payroll", false, false)]
fn tenant_access(#[case] tenant: &str, #[case] write: bool, #[case] allowed: bool) {
    let config = config();
    let subject = subject(&config, &["human_resources", "own_team"]);

    assert_eq!(allows(&config, &subject, tenant, write), allowed);
}

#[test]
fn the_map_lists_readable_tenants_and_the_private_one() {
    let config = config();
    let subject = subject(&config, &["human_resources", "own_team"]);

    let expected = BTreeMap::from(
        [
            ("finance", false),
            ("hr", true),
            ("kirk", true),
            ("team_kirk", true),
        ]
        .map(|(name, write)| (name.to_owned(), write)),
    );
    assert_eq!(map(&config, &subject), expected);
}

#[test]
fn all_access_writes_every_tenant() {
    let config = config();
    let subject = subject(&config, &["all_access"]);

    assert!(map(&config, &subject).values().all(|write| *write));
    assert_eq!(map(&config, &subject).len(), 6);
}

#[test]
fn kibana_user_writes_the_global_tenant_without_a_grant() {
    let config = config();
    let subject = subject(&config, &["kibana_user"]);

    assert!(allows(&config, &subject, "global_tenant", true));
}
