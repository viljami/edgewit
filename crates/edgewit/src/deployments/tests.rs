use rstest::rstest;

use super::*;
use crate::error::OpenSearchError;

fn attributes(given: &[(&str, &str)]) -> Attributes {
    let given = given.iter();
    given
        .map(|(name, value)| ((*name).to_owned(), (*value).to_owned()))
        .collect()
}

#[test]
fn a_deployment_is_kept_until_it_is_finished() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::load(dir.path()).unwrap();
    let blue = attributes(&[("paint", "blue")]);
    store.start("one", blue.clone()).unwrap();
    store.start("one", blue.clone()).unwrap();

    let other = Store::load(dir.path()).unwrap();
    let shown = json!({"one": {"state": "DRAIN", "attributes": {"paint": "blue"}}});
    assert_eq!(other.shown(None), shown);
    assert_eq!(other.shown(Some("one")), shown);
    assert_eq!(other.shown(Some("on")), json!({}));
    assert_eq!(other.drains(), Drains(vec![blue]));

    store.finish("two").unwrap();
    store.finish("one").unwrap();
    assert_eq!(other.shown(None), shown);
    other.reload().unwrap();
    assert_eq!(other.shown(None), json!({}));
}

/// OpenSearch lists several names in the order of a Java `HashMap`.
#[rstest]
#[case::other_names("c", &[("size", "9"), ("q", "2")], "deployment attribute keys [q, size] must match existing deployment keys [size, paint]")]
#[case::fewer_names("c", &[("size", "9")], "deployment attribute keys [size] must match existing deployment keys [size, paint]")]
#[case::other_values(
    "one",
    &[("size", "1"), ("paint", "4")],
    "deployment [one] is not allowed to update targeting attributes to {size=1, paint=4}, already targeted {size=1, paint=3}"
)]
#[case::one_value_taken("c", &[("size", "8"), ("paint", "3")], "deployment [one] already targets attribute paint=3")]
fn deployments_must_go_together(
    #[case] id: &str,
    #[case] given: &[(&str, &str)],
    #[case] reason: &str,
) {
    let store = Store::default();
    let first = attributes(&[("size", "1"), ("paint", "3")]);
    store.start("one", first).unwrap();

    let refused = store.start(id, attributes(given)).unwrap_err();

    assert_eq!(OpenSearchError::from(refused).reason(), reason);
    assert_eq!(store.drains().0.len(), 1);
}

#[test]
fn two_deployments_drain_different_nodes() {
    let store = Store::default();
    store
        .start("one", attributes(&[("paint", "blue")]))
        .unwrap();
    store
        .start("two", attributes(&[("paint", "green")]))
        .unwrap();

    assert_eq!(store.drains().0.len(), 2);
}

#[test]
fn a_file_that_cannot_be_read_is_an_error() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join(FILE)).unwrap();
    assert!(Store::load(dir.path()).is_err());
}

#[rstest]
#[case::underscore("_one", "blue", "deployment ID must not start with '_'")]
#[case::space("o ne", "blue", "deployment ID must not contain whitespace")]
#[case::empty("one", "", "attribute value for key [paint] must not be empty")]
#[case::star("one", "b*", "attribute value [b*] must not contain '*'")]
fn an_id_and_attributes_are_checked(#[case] id: &str, #[case] value: &str, #[case] reason: &str) {
    let refused = Store::default().start(id, attributes(&[("paint", value)]));
    let refused = OpenSearchError::from(refused.unwrap_err());
    assert_eq!(refused.reason(), reason);
}
