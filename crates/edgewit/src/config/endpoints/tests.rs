use rstest::rstest;

use super::{Disabled, ENDPOINTS, METHODS, all, place};

fn read(text: &str) -> Result<Disabled, String> {
    toml::from_str(text).map_err(|err| err.message().to_owned())
}

/// As `ROLES GET`, in order.
fn told(disabled: &Disabled, roles: &[&str]) -> Vec<String> {
    let roles: Vec<String> = roles.iter().map(|&role| role.to_owned()).collect();
    let requests = disabled.of(&roles);
    requests
        .iter()
        .map(|&(endpoint, method)| format!("{} {}", ENDPOINTS[endpoint], METHODS[method]))
        .collect()
}

const LISTS: &str = r#"
    half = { ROLES = ["PUT", "DELETE"], ROLESMAPPING = ["GET"] }
    quarter = { roles = ["put", "GET"], CACHE = [] }
    nothing = {}
    global = { TENANTS = ["DELETE"] }
"#;

#[rstest]
#[case::no_role(&[], &["TENANTS DELETE"])]
#[case::a_role_without_a_list(&["other", "nothing"], &["TENANTS DELETE"])]
#[case::one(&["half"], &["ROLES PUT", "ROLES DELETE", "ROLESMAPPING GET", "TENANTS DELETE"])]
#[case::one_beside_a_free_one(&["quarter", "other", "nothing"], &["ROLES GET", "ROLES PUT", "TENANTS DELETE"])]
#[case::what_both_switch_off(&["half", "quarter"], &["ROLES PUT", "TENANTS DELETE"])]
fn a_user_may_not_what_each_of_its_lists_switches_off(
    #[case] roles: &[&str],
    #[case] expected: &[&str],
) {
    assert_eq!(told(&read(LISTS).unwrap(), roles), expected);
}

#[test]
fn a_star_is_every_method() {
    let disabled = read(r#"a = { AUDIT = ["GET", " * "] }"#).unwrap();
    assert_eq!(told(&disabled, &["a"]).len(), METHODS.len());
    assert_eq!(disabled.roles().collect::<Vec<_>>(), ["a"]);
    assert!(disabled.of_everybody().is_empty());
}

#[test]
fn every_request_is_every_method_of_every_endpoint() {
    assert_eq!(all().len(), ENDPOINTS.len() * METHODS.len());
    assert_eq!(place(&ENDPOINTS, "ssl"), Some(17));
}

#[rstest]
#[case::an_endpoint(r#"a = { ROLE = ["GET"] }"#, "a: there is no endpoint [ROLE]")]
#[case::a_method(r#"global = { ROLES = ["FLY"] }"#, "global.ROLES: no method [FLY]")]
fn a_name_that_there_is_not_is_refused(#[case] text: &str, #[case] expected: &str) {
    assert_eq!(read(text).unwrap_err().trim(), expected);
}
