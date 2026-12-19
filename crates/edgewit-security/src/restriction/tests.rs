//! `dls` variables.

use std::collections::BTreeMap;

use rstest::rstest;

use super::{MATCH_NONE, substitute};
use crate::user::User;

fn user(name: &str) -> User {
    User {
        name: name.to_owned(),
        backend_roles: vec!["crew".to_owned(), "eng".to_owned()],
        attributes: BTreeMap::from([("dept".to_owned(), "ops".to_owned())]),
        security_roles: Vec::new(),
    }
}

#[rstest]
#[case::name(
    r#"{"term":{"owner":"${user.name}"}}"#,
    "kirk",
    r#"{"term":{"owner":"kirk"}}"#
)]
#[case::old_name(
    r#"{"term":{"owner":"${user_name}"}}"#,
    "kirk",
    r#"{"term":{"owner":"kirk"}}"#
)]
#[case::roles(
    r#"{"terms":{"team":["${user.roles}"]}}"#,
    "kirk",
    r#"{"terms":{"team":["crew,eng"]}}"#
)]
#[case::attribute(
    r#"{"term":{"dept":"${attr.internal.dept}"}}"#,
    "kirk",
    r#"{"term":{"dept":"ops"}}"#
)]
#[case::quote_escaped(
    r#"{"term":{"owner":"${user.name}"}}"#,
    r#"x"}},"y":{"#,
    r#"{"term":{"owner":"x\"}},\"y\":{"}}"#
)]
#[case::unknown(r#"{"term":{"dept":"${attr.internal.floor}"}}"#, "kirk", MATCH_NONE)]
#[case::none(r#"{"match_all":{}}"#, "kirk", r#"{"match_all":{}}"#)]
fn variables_are_filled_in(#[case] query: &str, #[case] name: &str, #[case] expected: &str) {
    assert_eq!(substitute(query, &user(name)), expected);
}
