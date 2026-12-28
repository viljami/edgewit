use rstest::rstest;
use serde_json::{Value, json};

use super::{Viewer, Who};

fn who(name: &str, backend_roles: &[&str]) -> Who {
    let roles = backend_roles.iter().map(|&role| role.to_owned()).collect();
    Who {
        user: Some((name.to_owned(), vec!["r".to_owned()], roles)),
        ..Who::default()
    }
}

fn backend_roles(roles: &[&str]) -> Viewer {
    Viewer::BackendRoles(roles.iter().map(|&role| role.to_owned()).collect())
}

#[rstest]
#[case::all(Viewer::Everything, [true; 4], true, None)]
#[case::by_name(
    Viewer::Name("ann".to_owned()), [true, false, false, false], true, Some(json!({"term": {"username": "ann"}}))
)]
#[case::by_backend_roles(
    backend_roles(&["x", "ops"]), [true, true, false, false], true, Some(json!({"terms": {"backend_roles": ["x", "ops"]}}))
)]
#[case::without_backend_roles(backend_roles(&[]), [false; 4], false, Some(json!({"terms": {"backend_roles": []}})))]
fn a_viewer_sees_searches(
    #[case] viewer: Viewer,
    #[case] sees: [bool; 4],
    #[case] sees_any: bool,
    #[case] query: Option<Value>,
) {
    let searches = [
        Some(who("ann", &["dev", "ops"])),
        Some(who("bob", &["ops"])),
        Some(who("cid", &[])),
        Some(Who::default()),
    ];
    assert_eq!(
        searches.each_ref().map(|who| viewer.sees(who.as_ref())),
        sees
    );
    assert_eq!(viewer.sees(None), viewer == Viewer::Everything);
    assert_eq!(viewer.sees_any(), sees_any);
    assert_eq!(viewer.query(), query);
}
