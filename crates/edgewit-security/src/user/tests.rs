//! Role mapping: users, backend roles, `and_backend_roles`, hosts and directly given roles.

use std::net::IpAddr;

use rstest::rstest;

use super::User;
use crate::{fixtures::config, model::SecurityConfig};

fn user(name: &str, backend_roles: &[&str]) -> User {
    User {
        name: name.to_owned(),
        backend_roles: backend_roles.iter().map(|&role| role.to_owned()).collect(),
        attributes: std::collections::BTreeMap::new(),
        security_roles: Vec::new(),
    }
}

fn mapping() -> SecurityConfig {
    config(
        "",
        "",
        r#"
by_user:
  users: ["kirk", "spock*"]
by_backend_role:
  backend_roles: ["captain"]
by_all_backend_roles:
  and_backend_roles: ["engineer", "officer"]
by_host:
  hosts: ["10.0.0.*"]
"#,
        "",
    )
}

#[rstest]
#[case::named("kirk", &[], None, &["by_user"])]
#[case::named_by_pattern("spock2", &[], None, &["by_user"])]
#[case::backend_role("picard", &["captain"], None, &["by_backend_role"])]
#[case::all_backend_roles("scotty", &["engineer", "officer"], None, &["by_all_backend_roles"])]
#[case::not_all_backend_roles("scotty", &["engineer"], None, &[])]
#[case::host("data", &[], Some("10.0.0.7"), &["by_host"])]
#[case::other_host("data", &[], Some("10.0.1.7"), &[])]
#[case::several("kirk", &["captain"], None, &["by_backend_role", "by_user"])]
fn roles_are_mapped_by_name_backend_role_and_host(
    #[case] name: &str,
    #[case] backend_roles: &[&str],
    #[case] host: Option<&str>,
    #[case] expected: &[&str],
) {
    let host: Option<IpAddr> = host.map(|host| host.parse().expect("ip"));

    let roles = user(name, backend_roles).mapped_roles(&mapping(), host);

    assert_eq!(
        roles.iter().map(String::as_str).collect::<Vec<_>>(),
        expected
    );
}

#[test]
fn a_backend_role_is_never_a_role_by_itself() {
    let roles = user("kirk", &["all_access"]).mapped_roles(&config("", "", "", ""), None);

    assert!(roles.is_empty());
}

#[test]
fn roles_given_to_the_user_count_without_a_mapping() {
    let mut kirk = user("kirk", &[]);
    kirk.security_roles = vec!["readall".to_owned()];

    let roles = kirk.mapped_roles(&config("", "", "", ""), None);

    assert!(roles.contains("readall"));
}

#[test]
fn a_user_reads_as_opensearch_writes_it_in_errors() {
    assert_eq!(
        user("kirk", &["captain", "starfleet"]).to_string(),
        "User [name=kirk, backend_roles=[captain, starfleet], requestedTenant=null]"
    );
}

/// Those of API keys and plugins, which nobody else may claim.
#[rstest::rstest]
#[case("token:x", true)]
#[case("plugin:x", true)]
#[case("tokens", false)]
#[case("ann", false)]
fn some_names_are_reserved(#[case] name: &str, #[case] expected: bool) {
    let user = User {
        name: name.to_owned(),
        ..User::anonymous()
    };
    assert_eq!(user.is_reserved(), expected);
}
