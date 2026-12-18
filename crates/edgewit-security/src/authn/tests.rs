//! Authentication and its cache.

use std::net::IpAddr;

use super::Security;
use crate::{
    fixtures::{HASH, PASSWORD, config},
    password::Policy,
};

fn security() -> Security {
    Security::new(
        config(
            &format!("kirk:\n  hash: \"{HASH}\"\n  backend_roles: [\"admin\"]\n"),
            "",
            "all_access:\n  backend_roles: [\"admin\"]\n",
            "",
        ),
        Policy::default(),
    )
}

const HOST: Option<IpAddr> = None;

#[test]
fn the_right_password_authenticates_with_the_mapped_roles() {
    let subject = security()
        .authenticate("kirk", PASSWORD, HOST)
        .expect("authenticated");

    assert_eq!(subject.user.name, "kirk");
    assert!(subject.roles().contains("all_access"));
    assert!(subject.privileges.allows_cluster("cluster:monitor/health"));
}

#[test]
fn a_wrong_password_or_an_unknown_user_does_not() {
    let security = security();

    assert!(security.authenticate("kirk", "wrong", HOST).is_none());
    assert!(security.authenticate("nobody", PASSWORD, HOST).is_none());
}

#[test]
fn a_checked_credential_is_cached_and_only_that_one() {
    let security = security();
    assert!(security.cached("kirk", PASSWORD, HOST).is_none());

    security
        .authenticate("kirk", PASSWORD, HOST)
        .expect("authenticated");

    assert!(security.cached("kirk", PASSWORD, HOST).is_some());
    assert!(security.cached("kirk", "wrong", HOST).is_none());
    assert!(
        security
            .cached("kirk", PASSWORD, Some([10, 0, 0, 1].into()))
            .is_none()
    );
}

#[test]
fn replacing_the_configuration_empties_the_cache() {
    let security = security();
    security
        .authenticate("kirk", PASSWORD, HOST)
        .expect("authenticated");

    security.replace(config("", "", "", ""));

    assert!(security.cached("kirk", PASSWORD, HOST).is_none());
    assert!(security.authenticate("kirk", PASSWORD, HOST).is_none());
    assert!(security.config().roles["all_access"].is_static);
}
