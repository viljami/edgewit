use std::collections::BTreeSet;

use axum::http::HeaderValue;
use edgewit_security::{
    model::Tenant,
    privileges::{self, Privileges},
    user::User,
};
use rstest::rstest;

use super::*;

/// The user `name` with one role and one backend role.
fn subject(config: &SecurityConfig, name: &str, role: &str) -> Subject {
    let mut user = User::anonymous();
    name.clone_into(&mut user.name);
    user.backend_roles = vec![format!("{role}-staff")];
    let roles = BTreeSet::from([role.to_owned()]);
    let privileges = Privileges::compile(config, roles, &user, &privileges::Rules::default());
    Subject { user, privileges }
}

fn rules(filter: Filter) -> Rules {
    Rules {
        filter,
        admins_see_all: true,
        ignored: vec!["own_index".to_owned()],
    }
}

fn headers(tenant: Option<&str>) -> HeaderMap {
    let tenant = tenant.map(|name| HeaderValue::from_str(name).unwrap());
    tenant
        .map(|name| (tenants::HEADERS[0].parse().unwrap(), name))
        .into_iter()
        .collect()
}

#[test]
fn without_security_everything_is_seen() {
    let reader = Reader::new(None, &headers(Some("x")), rules(Filter::None)).unwrap();
    assert_eq!(reader.tenant, "");
    assert!(reader.may_see("x", &[]) && reader.sees_access());
    assert!(reader.needs().is_empty() && reader.names().is_empty());
    assert!(reader.permit(&SecurityConfig::default(), true).is_ok());
}

/// Whether kirk, a captain, sees an object of the tenant that has these names.
#[rstest]
#[case::anybody(Filter::None, None, "", "User:spock", true)]
#[case::of_another_tenant(Filter::None, None, "x", "User:kirk", false)]
#[case::own(Filter::User, None, "", "User:kirk", true)]
#[case::of_somebody_else(Filter::User, None, "", "User:spock", false)]
#[case::of_a_captain(Filter::Roles, None, "", "Role:captain", true)]
#[case::of_an_officer(Filter::Roles, None, "", "Role:officer", false)]
#[case::of_the_staff(Filter::BackendRoles, None, "", "BERole:captain-staff", true)]
#[case::of_other_staff(Filter::BackendRoles, None, "", "BERole:officer-staff", false)]
#[case::private(Filter::None, Some("__user__"), "__user__", "User:kirk", true)]
#[case::private_of_another(Filter::None, Some("__user__"), "__user__", "User:spock", false)]
fn a_user_sees_what_is_shared(
    #[case] filter: Filter,
    #[case] tenant: Option<&str>,
    #[case] belongs: &str,
    #[case] name: &str,
    #[case] sees: bool,
) {
    let kirk = subject(&SecurityConfig::default(), "kirk", "captain");
    let reader = Reader::new(Some(&kirk), &headers(tenant), rules(filter)).unwrap();
    assert_eq!(reader.may_see(belongs, &[name]), sees);
    assert!(!reader.sees_access());
}

#[test]
fn an_object_is_marked_with_its_writer() {
    let kirk = subject(&SecurityConfig::default(), "kirk", "captain");
    let reader = Reader::new(Some(&kirk), &headers(None), rules(Filter::None)).unwrap();
    let expected = ["User:kirk", "Role:captain", "BERole:captain-staff"];
    assert_eq!(reader.names(), expected);
}

#[rstest]
#[case::by_the_setting(true, None, &[])]
#[case::as_anybody(false, None, &["User:admin"])]
#[case::not_in_private(true, Some("__user__"), &["User:admin"])]
fn an_administrator_sees_all(
    #[case] admins_see_all: bool,
    #[case] tenant: Option<&str>,
    #[case] needs: &[&str],
) {
    let admin = subject(&SecurityConfig::default(), "admin", ADMIN);
    let rules = Rules {
        admins_see_all,
        ..rules(Filter::User)
    };
    let reader = Reader::new(Some(&admin), &headers(tenant), rules).unwrap();
    assert_eq!(reader.needs(), needs);
    assert!(reader.sees_access());
}

#[rstest]
#[case::nobody(None, Filter::User, "Filter-by enabled with security disabled")]
#[case::nobody_with_roles(
    None,
    Filter::Roles,
    "User doesn't have roles configured. Contact administrator."
)]
#[case::nobody_with_backend_roles(
    None,
    Filter::BackendRoles,
    "User doesn't have backend roles configured. Contact administrator."
)]
#[case::an_ignored_role(
    Some("own_index"),
    Filter::Roles,
    "No distinguishing roles configured. Contact administrator."
)]
fn who_lacks_what_objects_are_shared_by_is_refused(
    #[case] role: Option<&str>,
    #[case] filter: Filter,
    #[case] reason: &str,
) {
    let user = role.map(|role| subject(&SecurityConfig::default(), "kirk", role));
    let error = Reader::new(user.as_ref(), &headers(None), rules(filter)).unwrap_err();
    assert_eq!(
        (error.status(), error.reason()),
        (StatusCode::FORBIDDEN, reason)
    );
}

#[rstest]
#[case::none(None, true)]
#[case::own(Some("__user__"), true)]
#[case::without_a_permission(Some("bridge"), false)]
#[case::unknown(Some("x"), false)]
fn a_tenant_needs_a_permission(#[case] tenant: Option<&str>, #[case] may: bool) {
    let mut config = SecurityConfig::default();
    config
        .tenants
        .insert("bridge".to_owned(), Tenant::default());
    let kirk = subject(&config, "kirk", "captain");
    let reader = Reader::new(Some(&kirk), &headers(tenant), rules(Filter::None)).unwrap();
    assert_eq!(reader.permit(&config, false).is_ok(), may);
}

#[test]
fn the_settings_are_read() {
    let rules = Rules::of(&Store::default());
    assert_eq!(rules.filter, Filter::None);
    assert!(rules.admins_see_all);
    assert_eq!(rules.ignored.len(), 4);
}
