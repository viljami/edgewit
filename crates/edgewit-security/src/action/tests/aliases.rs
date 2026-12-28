//! The permissions of the requests that put or remove one alias.

use rstest::rstest;

use super::super::{Access, Body, Required, classify};

#[rstest]
#[case::singular("/logs-1/_alias/logs")]
#[case::plural("/logs-1/_aliases/logs")]
fn removing_an_alias_needs_the_permission_on_index_and_alias(#[case] path: &str) {
    assert_eq!(
        classify("DELETE", path),
        Access::Check(Required {
            indices: vec![
                ("indices:admin/aliases", "logs-1".to_owned()),
                ("indices:admin/aliases", "logs".to_owned()),
            ],
            ..Required::default()
        })
    );
}

/// The body may name other indices and another alias than the path.
#[rstest]
#[case::in_the_path("/logs-1/_alias/logs", Some("logs-1"), Some("logs"))]
#[case::plural("/logs-1/_aliases/logs", Some("logs-1"), Some("logs"))]
#[case::index("/logs-1/_aliases", Some("logs-1"), None)]
#[case::alias("/_alias/logs", None, Some("logs"))]
#[case::in_the_body("/_alias", None, None)]
fn putting_an_alias_is_checked_with_its_body(
    #[case] path: &str,
    #[case] index: Option<&str>,
    #[case] name: Option<&str>,
) {
    let [index, name] = [index, name].map(|part| part.map(str::to_owned));
    assert_eq!(
        classify("PUT", path),
        Access::Check(Required {
            body: Some(Body::Alias { index, name }),
            ..Required::default()
        })
    );
}

#[rstest]
#[case::all("/_alias", "*")]
#[case::one("/_alias/logs", "*")]
#[case::plural("/_aliases", "*")]
#[case::of_an_index("/logs-1/_alias", "logs-1")]
#[case::one_of_an_index("/logs-1/_alias/logs", "logs-1")]
fn reading_aliases_needs_the_permission_on_the_indices_shown(
    #[case] path: &str,
    #[case] of: &str,
    #[values("GET", "HEAD")] method: &str,
) {
    assert_eq!(
        classify(method, path),
        Access::Check(Required {
            indices: vec![("indices:admin/aliases/get", of.to_owned())],
            ..Required::default()
        })
    );
}
