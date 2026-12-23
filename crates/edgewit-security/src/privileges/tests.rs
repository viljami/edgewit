//! Privilege evaluation: action groups, index patterns, user variables and the REST admin permissions.

use std::collections::{BTreeMap, BTreeSet};

use rstest::rstest;

use super::{Privileges, expand, substitute};
use crate::{fixtures::config, pattern::Pattern, user::User};

fn kirk() -> User {
    User {
        name: "kirk".to_owned(),
        backend_roles: vec!["captain".to_owned()],
        attributes: BTreeMap::from([("dept".to_owned(), "eng".to_owned())]),
        security_roles: Vec::new(),
    }
}

fn privileges(roles: &[&str]) -> Privileges {
    let config = config(
        "",
        r#"
logs_reader:
  cluster_permissions: ["cluster_composite_ops_ro"]
  index_permissions:
    - index_patterns: ["logs-*"]
      allowed_actions: ["read"]
writer:
  cluster_permissions: ["cluster_monitor", "custom"]
  index_permissions:
    - index_patterns: ["metrics", "dept-${attr.internal.dept}"]
      allowed_actions: ["crud", "create_index"]
security_admin:
  cluster_permissions: ["restapi:admin/internalusers"]
"#,
        "",
        "custom:\n  allowed_actions: [\"cluster:admin/custom/*\"]\n",
    );
    let roles: BTreeSet<String> = roles.iter().map(|&role| role.to_owned()).collect();
    Privileges::compile(&config, roles, &kirk(), &crate::mask::Config::default())
}

#[rstest]
#[case::read_group_search("indices:data/read/search", "logs-1", true)]
#[case::read_group_get("indices:data/read/get", "logs-1", true)]
#[case::read_group_no_write("indices:data/write/index", "logs-1", false)]
#[case::other_index("indices:data/read/search", "metrics", false)]
fn index_permissions_apply_to_matching_indices(
    #[case] action: &str,
    #[case] index: &str,
    #[case] allowed: bool,
) {
    assert_eq!(
        privileges(&["logs_reader"]).allows_index(action, index),
        allowed
    );
}

#[test]
fn groups_expand_through_other_groups() {
    let writer = privileges(&["writer"]);

    // crud -> read + write; create_index -> indices:admin/create.
    assert!(writer.allows_index("indices:data/read/search", "metrics"));
    assert!(writer.allows_index("indices:data/write/bulk[s]", "metrics"));
    assert!(writer.allows_index("indices:admin/create", "metrics"));
    assert!(writer.allows_cluster("cluster:monitor/health"));
    assert!(writer.allows_cluster("cluster:admin/custom/thing"));
    assert!(!writer.allows_cluster("cluster:admin/settings/update"));
}

#[test]
fn user_attributes_fill_index_patterns() {
    let writer = privileges(&["writer"]);

    assert!(writer.allows_index("indices:data/read/search", "dept-eng"));
    assert!(!writer.allows_index("indices:data/read/search", "dept-ops"));
}

#[test]
fn several_roles_add_up() {
    let both = privileges(&["logs_reader", "writer"]);

    assert!(both.allows_index("indices:data/read/search", "logs-1"));
    assert!(both.allows_index("indices:data/write/index", "metrics"));
}

#[test]
fn all_access_allows_everything_but_rest_admin_permissions() {
    let all = privileges(&["all_access"]);

    assert!(all.allows_cluster("cluster:admin/settings/update"));
    assert!(all.allows_index("indices:admin/delete", "anything"));
    assert!(!all.allows_cluster("restapi:admin/internalusers"));
}

#[test]
fn a_rest_admin_permission_counts_only_when_listed() {
    let admin = privileges(&["security_admin"]);

    assert!(admin.allows_cluster("restapi:admin/internalusers"));
    assert!(!admin.allows_cluster("restapi:admin/roles"));
}

#[test]
fn a_pattern_request_is_allowed_only_inside_a_granted_pattern() {
    let reader = privileges(&["logs_reader"]);

    assert!(reader.allows_pattern("indices:data/read/search", "logs-2026*"));
    assert!(!reader.allows_pattern("indices:data/read/search", "*"));
}

#[test]
fn unknown_roles_and_no_roles_allow_nothing() {
    let none = privileges(&["does_not_exist"]);

    assert!(!none.allows_cluster("cluster:monitor/health"));
    assert!(!none.allows_index("indices:data/read/search", "logs-1"));
}

#[test]
fn a_group_that_names_itself_expands_once() {
    let groups = config(
        "",
        "",
        "",
        "loop:\n  allowed_actions: [\"loop\", \"cluster:monitor/health\"]\n",
    )
    .action_groups;

    assert_eq!(expand(&groups, "loop"), ["cluster:monitor/health"]);
}

#[rstest]
#[case::user_name("${user.name}-logs", "kirk-logs")]
#[case::user_name_legacy("${user_name}", "kirk")]
#[case::roles("${user.roles}", "captain")]
#[case::attribute("dept-${attr.internal.dept}", "dept-eng")]
#[case::missing_attribute("dept-${attr.internal.nope}", "\"")]
#[case::no_variables("logs-*", "logs-*")]
fn index_pattern_variables(#[case] pattern: &str, #[case] expected: &str) {
    assert_eq!(substitute(pattern, &kirk()), expected);
}

#[test]
fn a_user_name_with_a_wildcard_widens_nothing() {
    let mut star = kirk();
    star.name = "*".to_owned();

    assert_eq!(substitute("${user.name}", &star), "\"");
}

/// An identity provider may let its users choose a name or a claim.
#[rstest]
#[case::its_own("red", "logs-red-1", true)]
#[case::another("red", "payroll-1", false)]
#[case::alternatives("x|payroll", "payroll-1", false)]
#[case::any_character("r.d", "logs-red-1", false)]
#[case::a_dot("r.d", "logs-r.d-1", true)]
#[case::a_class("[a-z]+", "logs-red-1", false)]
fn a_value_in_a_regular_expression_stands_for_itself(
    #[case] name: &str,
    #[case] index: &str,
    #[case] matches: bool,
) {
    let mut user = kirk();
    user.name = name.to_owned();

    let pattern = Pattern::new(&substitute(r"/logs-${user.name}-\d+/", &user));

    assert_eq!(pattern.matches(index), matches);
}

fn restricted(roles: &str) -> Privileges {
    let config = config("", roles, "", "");
    let roles: BTreeSet<String> = ["a", "b"].iter().map(|&role| role.to_owned()).collect();
    Privileges::compile(&config, roles, &kirk(), &crate::mask::Config::default())
}

#[test]
fn queries_of_every_matching_grant_join_and_fields_of_each_stay_apart() {
    let privileges = restricted(
        r#"
a:
  index_permissions:
    - index_patterns: ["logs-*"]
      dls: '{"term":{"owner":"${user.name}"}}'
      fls: ["~ssn"]
      allowed_actions: ["read"]
b:
  index_permissions:
    - index_patterns: ["logs-web", "metrics"]
      dls: '{"term":{"public":true}}'
      fls: ["title", "body"]
      allowed_actions: ["indices:monitor/*"]
"#,
    );

    let web = privileges.restriction(&["logs-web"]).expect("restricted");
    let app = privileges.restriction(&["logs-app"]).expect("restricted");

    assert!(privileges.restricts());
    assert_eq!(
        web.queries,
        [
            r#"{"term":{"owner":"kirk"}}"#,
            r#"{"term":{"public":true}}"#
        ]
    );
    assert_eq!(web.fields, [vec!["~ssn"], vec!["title", "body"]]);
    assert_eq!(app.queries, [r#"{"term":{"owner":"kirk"}}"#]);
    assert_eq!(privileges.restriction(&["other"]), None);
}

#[test]
fn an_alias_name_brings_its_grants() {
    let privileges = restricted(
        r#"
a:
  index_permissions:
    - index_patterns: ["shared"]
      fls: ["~secret"]
      allowed_actions: ["read"]
"#,
    );

    assert_eq!(
        privileges
            .restriction(&["logs-1", "shared"])
            .map(|restriction| restriction.fields),
        Some(vec![vec!["~secret".to_owned()]])
    );
}

#[test]
fn a_grant_without_restrictions_does_not_lift_another() {
    let privileges = restricted(
        r#"
a:
  index_permissions:
    - index_patterns: ["logs"]
      dls: '{"term":{"public":true}}'
      allowed_actions: ["read"]
b:
  index_permissions:
    - index_patterns: ["*"]
      allowed_actions: ["read"]
"#,
    );

    assert_eq!(
        privileges
            .restriction(&["logs"])
            .map(|restriction| restriction.queries),
        Some(vec![r#"{"term":{"public":true}}"#.to_owned()])
    );
    assert!(!restricted("b:\n  index_permissions: []\n").restricts());
}

#[test]
fn masked_fields_of_every_matching_grant_count() {
    let privileges = restricted(
        r#"
a:
  index_permissions:
    - index_patterns: ["patients-*"]
      masked_fields: ["ssn"]
      allowed_actions: ["read"]
b:
  index_permissions:
    - index_patterns: ["patients-2026"]
      masked_fields: ["phone::SHA-256"]
      allowed_actions: ["read"]
"#,
    );

    assert!(privileges.restricts());
    let restriction = privileges
        .restriction(&["patients-2026"])
        .expect("restricted");
    assert_eq!(restriction.masks, [vec!["ssn"], vec!["phone::SHA-256"]]);
    let masks = restriction.masks().expect("masks");
    assert!(masks.masks("ssn") && masks.masks("phone") && !masks.masks("name"));
    assert_eq!(
        privileges
            .restriction(&["patients-2025"])
            .map(|restriction| restriction.masks),
        Some(vec![vec!["ssn".to_owned()]])
    );
}
