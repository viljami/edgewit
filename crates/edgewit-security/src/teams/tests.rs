use rstest::rstest;

use super::*;

fn roles(names: &str) -> Vec<String> {
    names.split_whitespace().map(str::to_owned).collect()
}

#[rstest]
#[case::the_same("a b", "b a", [true, true, true])]
#[case::one_of_two("a", "a b", [false, false, true])]
#[case::more_than_needed("a b", "a", [true, false, true])]
#[case::others("a", "b", [false, false, false])]
#[case::nobodys("a", "", [true, false, false])]
#[case::a_user_without_any("", "a", [false, false, false])]
fn a_user_needs_the_backend_roles_that_the_setting_says(
    #[case] own: &str,
    #[case] of: &str,
    #[case] opens: [bool; 3],
) {
    let read = Sharing::NAMES.map(|name| {
        Sharing::read(name).is_some_and(|sharing| sharing.opens(&roles(own), &roles(of)))
    });
    assert_eq!(read, opens);
}

#[test]
fn no_other_name_is_known() {
    assert_eq!(Sharing::read("All"), None);
    assert_eq!(Sharing::default(), Sharing::Intersect);
}

#[rstest]
#[case::its_writers(None, None, Ok("a b"))]
#[case::some_of_them(Some("a"), None, Ok("a"))]
#[case::as_it_was(None, Some("b c"), Ok("b c"))]
#[case::one_less(Some("a"), Some("a b"), Ok("a"))]
#[case::one_more(Some("a b"), Some("a"), Ok("a b"))]
#[case::those_of_others_stay(Some("a"), Some("b c"), Ok("c a"))]
#[case::nobody(Some(""), Some("a"), Err(Unfit::Nobody))]
#[case::others(Some("a c"), Some("a c"), Err(Unfit::Foreign))]
fn a_user_shares_with_their_own_backend_roles(
    #[case] asked: Option<&str>,
    #[case] before: Option<&str>,
    #[case] after: Result<&str, Unfit>,
) {
    let member = Member {
        backend_roles: roles("a b"),
        is_admin: false,
    };
    let before = before.map(roles);
    let shared = member.sharing_with(asked.map(roles), before.as_deref());
    assert_eq!(shared, after.map(roles));
}

#[rstest]
#[case(Some("x"), "x")]
#[case(Some(""), "")]
#[case(None, "b")]
fn an_administrator_shares_with_whom_they_like(#[case] asked: Option<&str>, #[case] after: &str) {
    let member = Member {
        backend_roles: roles("a"),
        is_admin: true,
    };
    let shared = member.sharing_with(asked.map(roles), Some(&roles("b")));
    assert_eq!(shared, Ok(roles(after)));
}
