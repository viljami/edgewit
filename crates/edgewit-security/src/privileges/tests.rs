//! Privilege evaluation: action groups, index patterns, user variables and the REST admin permissions.

use std::collections::{BTreeMap, BTreeSet};

use rstest::rstest;

use super::{Privileges, Rules, expand, substitute};
use crate::{
    fixtures::config,
    model::{Role, SecurityConfig},
    pattern::Pattern,
    protection::Protection,
    restriction::MATCH_NONE,
    user::User,
};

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
    Privileges::compile(&config, roles, &kirk(), &Rules::default())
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
    Privileges::compile(&config, roles, &kirk(), &Rules::default())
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

    let web = privileges
        .restriction(&["logs-web"], false)
        .expect("restricted");
    let app = privileges
        .restriction(&["logs-app"], false)
        .expect("restricted");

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
    assert_eq!(privileges.restriction(&["other"], false), None);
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
            .restriction(&["logs-1", "shared"], false)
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
            .restriction(&["logs"], false)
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
        .restriction(&["patients-2026"], false)
        .expect("restricted");
    assert_eq!(restriction.masks, [vec!["ssn"], vec!["phone::SHA-256"]]);
    let masks = restriction.masks().expect("masks");
    assert!(masks.masks("ssn") && masks.masks("phone") && !masks.masks("name"));
    assert_eq!(
        privileges
            .restriction(&["patients-2025"], false)
            .map(|restriction| restriction.masks),
        Some(vec![vec!["ssn".to_owned()]])
    );
}

/// A role that restricts `logs` in every way, and one that has `rest` of the restrictions.
fn beside(rest: &str) -> Privileges {
    restricted(&format!(
        r#"
a:
  index_permissions:
    - index_patterns: ["logs"]
      dls: '{{"term":{{"public":true}}}}'
      fls: ["~ssn"]
      masked_fields: ["phone"]
      allowed_actions: ["read"]
b:
  index_permissions:
    - index_patterns: ["log*"]
      allowed_actions: ["indices:monitor/*"]
{rest}"#
    ))
}

/// Each restriction is lifted by itself: by a grant without it, whatever else that one restricts or allows.
#[rstest]
#[case::nothing("", [0, 0, 0])]
#[case::a_query("      dls: '{\"match_all\":{}}'\n", [2, 0, 0])]
#[case::fields("      fls: [\"~a\"]\n", [0, 2, 0])]
#[case::masks("      masked_fields: [\"a\"]\n", [0, 0, 2])]
fn a_grant_without_a_restriction_lifts_it_when_asked(#[case] rest: &str, #[case] left: [usize; 3]) {
    let privileges = beside(rest);
    let counted = |names: &[&str], empty_lifts| {
        let found = privileges.restriction(names, empty_lifts);
        found.map(|found| [found.queries.len(), found.fields.len(), found.masks.len()])
    };

    assert_eq!(
        counted(&["logs"], true),
        Some(left).filter(|left| *left != [0, 0, 0])
    );
    let all = left.map(|count| count.max(1));
    assert_eq!(counted(&["logs"], false), Some(all));
    assert!(privileges.restricts());
}

/// `b` reads an index that is for `boss`; so does `boss`.
#[rstest]
#[case::another("b", true)]
#[case::one_of_the_roles("boss", false)]
fn a_protected_index_is_for_its_roles(#[case] role: &str, #[case] is_kept_out: bool) {
    let config = config(
        "",
        "b:\n  index_permissions:\n    - index_patterns: [\"*\"]\n      allowed_actions: [\"*\"]\n",
        "",
        "",
    );
    let rules = Rules {
        protection: Protection::new(&["guard*".to_owned()], &["bo*".to_owned()]),
        ..Rules::default()
    };
    let privileges = Privileges::compile(&config, [role.to_owned()].into(), &kirk(), &rules);
    let hidden = |names: &[&str]| {
        privileges
            .restriction(names, true)
            .map(|hides| hides.queries)
    };

    assert_eq!(privileges.is_kept_out(), is_kept_out);
    assert_eq!(privileges.restricts(), is_kept_out);
    assert_eq!(
        privileges.forbids("indices:data/write/index", "guarded"),
        is_kept_out
    );
    assert!(!privileges.forbids("indices:data/write/index", "logs"));
    assert!(!privileges.forbids("indices:data/read/search", "guarded"));
    assert_eq!(
        hidden(&["guarded", "logs"]),
        is_kept_out.then(|| vec![MATCH_NONE.to_owned()])
    );
    assert_eq!(hidden(&["logs", "guarded"]), None);
}

#[rstest]
#[case::nothing("", false)]
#[case::a_query("      dls: '{\"match_all\":{}}'\n", true)]
#[case::fields("      fls: [\"~a\"]\n", true)]
#[case::masks("      masked_fields: [\"a\"]\n", true)]
fn each_restriction_alone_restricts(#[case] rest: &str, #[case] expected: bool) {
    let grant = "a:\n  index_permissions:\n    - index_patterns: [\"*\"]\n";

    assert_eq!(restricted(&format!("{grant}{rest}")).restricts(), expected);
}

/// A role that no configuration names, as that of an API key, has what it says.
#[test]
fn a_role_of_its_own_gives_its_permissions() {
    let role: Role = serde_json::from_value(serde_json::json!({
        "index_permissions": [{"index_patterns": ["logs"], "allowed_actions": ["indices:data/read/*"]}]
    }))
    .expect("a role");

    let privileges = Privileges::of_role(
        &SecurityConfig::default(),
        &role,
        &kirk(),
        &Rules::default(),
    );

    assert!(privileges.allows_index("indices:data/read/search", "logs"));
    assert!(!privileges.allows_index("indices:data/read/search", "other"));
}
